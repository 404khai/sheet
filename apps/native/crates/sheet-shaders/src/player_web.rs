//! A page draws its shaders as [`crate::element`]s inside its own frames, so nothing runs
//! elsewhere and nothing is read back. Only the programs have to arrive first.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rune::{ElementShader, Pixels, ShaderSpec};

use crate::{Params, Shader};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum JobKey {
    Node(String),
    Gallery(&'static str),
}

#[derive(Clone, Default)]
pub struct Frames {
    pub nodes: HashMap<String, ElementShader>,
    pub gallery: HashMap<&'static str, ElementShader>,
}

impl Frames {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.gallery.is_empty()
    }
}

/// One shader box the view shows.
#[derive(Clone, Debug)]
pub struct Job {
    pub key: JobKey,
    pub shader: &'static Shader,
    pub params: Params,
    pub size: (f32, f32),
    pub scale: f32,
    pub picture: Option<Pixels>,
    pub still: bool,
}

enum Program {
    Loading,
    Ready(ShaderSpec),
    Failed,
}

type Ask = Arc<dyn Fn(&'static str) + Send + Sync>;

#[derive(Default)]
struct State {
    ask: Option<Ask>,
    programs: HashMap<&'static str, Program>,
    /// What [`crate::element::picture`] made of a picture, which decodes and filters it.
    pictures: HashMap<(&'static str, Option<(u64, u64)>), Option<Pixels>>,
    reduced: bool,
}

#[derive(Clone, Default)]
pub struct Player(Arc<Mutex<State>>);

impl Player {
    pub fn spawn() -> Player {
        Player::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `ask` starts loading a program, which [`Player::supply`] later delivers.
    pub fn on_missing(&self, ask: impl Fn(&'static str) + Send + Sync + 'static) {
        self.state().ask = Some(Arc::new(ask));
    }

    /// `None` when the program could not be loaded.
    pub fn supply(&self, name: &'static str, wgsl: Option<String>) {
        self.state().programs.insert(name, wgsl.map_or(Program::Failed, |source| Program::Ready(ShaderSpec::new(source))));
    }

    /// Asks again for every program that failed. True when there was one.
    pub fn retry_failed(&self) -> bool {
        let mut state = self.state();
        let count = state.programs.len();
        state.programs.retain(|_, p| !matches!(p, Program::Failed));
        state.programs.len() != count
    }

    pub fn set_reduced_motion(&self, reduced: bool) {
        self.state().reduced = reduced;
    }

    pub fn set_live_visibility(&self, _: bool) {}

    pub fn refresh_visibility(&self) {}

    pub fn set_jobs(&self, jobs: Vec<Job>) -> Frames {
        let mut missing = Vec::new();
        let mut frames = Frames::default();
        let mut state = self.state();
        let State { programs, pictures, reduced, .. } = &mut *state;
        let mut used = Vec::with_capacity(jobs.len());
        for job in jobs {
            let name = job.shader.name.as_str();
            let program = programs.entry(name).or_insert_with(|| {
                missing.push(name);
                Program::Loading
            });
            let Program::Ready(source) = program else { continue };
            let key = (name, job.picture.as_ref().map(Pixels::signature));
            let picture = pictures.entry(key).or_insert_with(|| crate::element::picture(job.shader, job.picture.as_ref())).clone();
            used.push(key);
            let drawn = crate::element::element(job.shader, &job.params, source, picture.as_ref(), !job.still && !*reduced);
            match job.key {
                JobKey::Node(id) => { frames.nodes.insert(id, drawn); }
                JobKey::Gallery(name) => { frames.gallery.insert(name, drawn); }
            }
        }
        pictures.retain(|key, _| used.contains(key));
        let ask = state.ask.clone();
        drop(state);
        if let Some(ask) = ask { missing.into_iter().for_each(|name| ask(name)); }
        frames
    }
}
