//! Runs a kit's source in a process of its own: an interpreter with no files, network or
//! database, which can be stopped when a kit computes too long or takes too much memory.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use boa_engine::builtins::promise::PromiseState;
use boa_engine::object::builtins::JsPromise;
use boa_engine::{Context, JsArgs, JsResult, JsValue, NativeFunction, Source, js_string};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Atom, DEFAULT, Item, Kit, Layer, Skipped, Token, store::Sources};

/// The argument that makes this program a kit worker.
pub const WORKER: &str = "--kit-worker";
const RUNTIME: &str = include_str!("runtime.js");
/// How long one component may take to draw.
const TIME: Duration = Duration::from_secs(if cfg!(debug_assertions) { 90 } else { 20 });
const MEMORY_KB: u64 = 1536 * 1024;
const LOOPS: u64 = 5_000_000;
const RECURSION: usize = 2_000;
/// The worker parses and draws on this stack, deeper than a main thread has.
const STACK: usize = 256 << 20;

#[derive(Serialize, Deserialize)]
struct Job {
    kit: Value,
    shared: Option<Value>,
    #[serde(default)]
    skip: BTreeSet<String>,
    #[serde(default)]
    jsx: Option<Value>,
}

/// What agents' JSX drew.
#[derive(Debug, Deserialize)]
pub struct Drawn {
    pub nodes: Vec<Layer>,
    uses: Vec<Value>,
}

fn host_icon(_: &JsValue, args: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
    let library = args.get_or_undefined(0).to_string(context)?.to_std_string_escaped();
    let name = args.get_or_undefined(1).to_string(context)?.to_std_string_escaped();
    let Some(library) = sheet_icons::Library::parse(&library) else { return Ok(JsValue::undefined()) };
    let draw = |library: sheet_icons::Library, name: &str| {
        let nodes = sheet_icons::nodes(library, name, &sheet_icons::Options::default())?;
        let shapes: Vec<_> = nodes.iter().skip(1).filter_map(|n| n.as_element()).map(|e| json!([e.tag, e.attributes])).collect();
        Some(json!({ "name": name, "viewBox": format!("0 0 {0} {0}", library.view_box()), "nodes": shapes }))
    };
    let found = draw(library, &name).or_else(|| {
        // Other sets name the same picture a little differently.
        let words: Vec<&str> = name.split('-').collect();
        (1..=words.len()).rev().find_map(|n| {
            let best = sheet_icons::search(&words[..n].join("-"), Some(sheet_icons::Library::Lucide), 1).pop()?;
            draw(best.library, &best.name)
        })
    });
    match found {
        Some(icon) => JsValue::from_json(&icon, context),
        None => Ok(JsValue::undefined()),
    }
}

struct Runtime(Context);

impl Runtime {
    fn new() -> Result<Runtime, String> {
        let mut context = Context::default();
        let limits = context.runtime_limits_mut();
        limits.set_loop_iteration_limit(LOOPS);
        limits.set_recursion_limit(RECURSION);
        limits.set_stack_size_limit(1 << 20);
        context.register_global_builtin_callable(js_string!("__icon"), 2, NativeFunction::from_fn_ptr(host_icon)).map_err(|e| e.to_string())?;
        context.eval(Source::from_bytes(RUNTIME)).map_err(|e| e.to_string())?;
        Ok(Runtime(context))
    }

    /// `SheetKit.<name>(...args)` as JSON, waiting for a promise.
    fn call(&mut self, name: &str, args: &[&Value]) -> Result<Value, String> {
        let list = args.iter().map(|a| serde_json::to_string(&a.to_string()).map(|s| format!("JSON.parse({s})"))).collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        let source = format!("SheetKit.{name}({})", list.join(","));
        let context = &mut self.0;
        let mut value = context.eval(Source::from_bytes(&source)).map_err(|e| e.to_string())?;
        if let Some(promise) = value.as_object().and_then(|o| JsPromise::from_object(o.clone()).ok()) {
            context.run_jobs().map_err(|e| e.to_string())?;
            value = match promise.state() {
                PromiseState::Fulfilled(v) => v,
                PromiseState::Rejected(e) => return Err(boa_engine::JsError::from_opaque(e).to_string()),
                PromiseState::Pending => return Err("the kit is waiting on something that never happens".into()),
            };
        }
        Ok(value.to_json(context).map_err(|e| e.to_string())?.unwrap_or(Value::Null))
    }
}

fn say(value: &Value) {
    let mut out = std::io::stdout().lock();
    // A closed pipe means nobody is waiting for the kit any more.
    if writeln!(out, "{value}").and_then(|()| out.flush()).is_err() {
        std::process::exit(1);
    }
}

fn work(job: &Job) -> Result<(), String> {
    let mut runtime = Runtime::new()?;
    runtime.call("open", &[&job.kit, job.shared.as_ref().unwrap_or(&Value::Null)])?;
    if let Some(jsx) = &job.jsx {
        say(&json!({ "drawn": runtime.call("jsx", &[jsx])? }));
        return Ok(());
    }
    let names: Vec<String> = serde_json::from_value(runtime.call("catalogue", &[])?).map_err(|e| e.to_string())?;
    say(&json!({ "tokens": runtime.call("tokens", &[])?, "names": names }));
    for name in names.iter().filter(|n| !job.skip.contains(*n)) {
        say(&json!({ "start": name }));
        match runtime.call("component", &[&json!(name)]) {
            Ok(item) => say(&json!({ "item": item })),
            Err(reason) => say(&json!({ "skipped": { "name": name, "reason": plain(&reason) } })),
        }
    }
    say(&json!({ "end": true }));
    Ok(())
}

/// The child's side: one job from stdin, results as lines on stdout.
pub fn worker() -> i32 {
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() {
        return 1;
    }
    let run = move || match serde_json::from_str::<Job>(&line).map_err(|e| e.to_string()).and_then(|job| work(&job)) {
        Ok(()) => 0,
        Err(error) => {
            say(&json!({ "error": error }));
            1
        }
    };
    std::thread::Builder::new().stack_size(STACK).spawn(run).ok().and_then(|t| t.join().ok()).unwrap_or(1)
}

/// Why a component can't be drawn, for a person. Code that trips over a value it was never
/// given wants data its kit has no example of.
fn plain(error: &str) -> String {
    if error.contains("TypeError") {
        return "It needs data its kit gives no example of.".into();
    }
    let line = error.lines().next().unwrap_or_default().trim_start_matches("Error: ");
    line.split(" (unknown at").next().unwrap_or(line).to_owned()
}

/// Resident memory of the worker. Windows has no cheap way to ask, so only time limits it there.
fn memory_kb(pid: u32) -> Option<u64> {
    if cfg!(target_os = "linux") {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?.split_whitespace().next()?.parse().ok()
    } else if cfg!(unix) {
        let out = Command::new("ps").args(["-o", "rss=", "-p", &pid.to_string()]).output().ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    } else {
        None
    }
}

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs `job`, handing each line to `each` until it returns false. An error is the worker's
/// own, or why it was stopped.
fn run(job: &Job, each: &mut dyn FnMut(Value) -> bool) -> Result<(), String> {
    let start = |e: std::io::Error| format!("The kit reader could not start ({e}).");
    let program = match std::env::var_os("SHEET_KIT_WORKER") {
        Some(program) => program.into(),
        // On Linux this still names the running program after an update replaced its file.
        None if cfg!(target_os = "linux") => "/proc/self/exe".into(),
        None => std::env::current_exe().map_err(start)?,
    };
    let mut worker = Worker(Command::new::<std::path::PathBuf>(program).args(["mcp", WORKER]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(start)?);
    let pid = worker.0.id();
    let (Some(mut input), Some(output)) = (worker.0.stdin.take(), worker.0.stdout.take()) else { return Err("The kit reader could not start.".into()) };
    let (lines, inbox) = sync_channel(64);
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines() {
            let Ok(line) = line else { break };
            if lines.send(line).is_err() { break }
        }
    });
    let text = serde_json::to_string(job).map_err(|e| e.to_string())?;
    writeln!(input, "{text}").map_err(start)?;
    let mut heard = Instant::now();
    loop {
        match inbox.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                heard = Instant::now();
                let value: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
                if let Some(error) = value["error"].as_str() {
                    return Err(plain(error));
                }
                if !each(value) {
                    return Ok(());
                }
            }
            Err(RecvTimeoutError::Disconnected) => return Err("It needs more than the kit reader can give it.".into()),
            Err(RecvTimeoutError::Timeout) if heard.elapsed() > TIME => return Err("It took too long to draw.".into()),
            Err(RecvTimeoutError::Timeout) if memory_kb(pid).is_some_and(|kb| kb > MEMORY_KB) => return Err("It used too much memory.".into()),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn keep_atom(kit: &mut Kit, value: Value, own_item: bool) -> Option<String> {
    let own = value["own"] == true;
    let mut value = value;
    value["kit"] = json!(if own { &kit.id } else { DEFAULT });
    let atom: Atom = serde_json::from_value(value).ok()?;
    let key = kit.atom_key(&atom.symbol, own);
    // The component's own page knows its best default content.
    if own_item || !kit.atoms.contains_key(&key) {
        kit.atoms.insert(key.clone(), atom);
    }
    Some(key)
}

fn shared(sources: &Sources) -> Option<Value> {
    (sources.id != DEFAULT).then(|| crate::store::shadcn_sources().and_then(|s| serde_json::to_value(s).ok())).flatten()
}

/// Draws every component of a kit. `progress` hears how many are done and stops it with false.
pub fn compile(sources: &Sources, mut kit: Kit, progress: &mut dyn FnMut(usize, usize) -> bool) -> Result<Kit, String> {
    let mut job = Job { kit: serde_json::to_value(sources).map_err(|e| e.to_string())?, shared: shared(sources), skip: BTreeSet::new(), jsx: None };
    let mut total = 0;
    loop {
        let mut current: Option<String> = None;
        let (mut ended, mut stopped) = (false, false);
        let done = &mut job.skip.clone();
        let result = run(&job, &mut |mut line| {
            if let Some(names) = line["names"].as_array() {
                total = names.len();
                kit.tokens = serde_json::from_value::<std::collections::BTreeMap<String, Token>>(line["tokens"].take()).unwrap_or_default();
            } else if let Some(name) = line["start"].as_str() {
                current = Some(name.to_owned());
            } else if line["end"] == true {
                ended = true;
                return false;
            } else {
                if let Ok(skipped) = serde_json::from_value::<Skipped>(line["skipped"].take()) {
                    kit.skipped.push(skipped);
                } else {
                    let mut value = line["item"].take();
                    let atom = value["atom"].take();
                    let uses = value["uses"].take();
                    if let Ok(mut item) = serde_json::from_value::<Item>(value) {
                        for used in uses.as_array().into_iter().flatten() {
                            keep_atom(&mut kit, used.clone(), false);
                        }
                        item.atom = keep_atom(&mut kit, atom, true);
                        kit.items.push(item);
                    }
                }
                done.extend(current.take());
                if !progress(done.len(), total) {
                    stopped = true;
                    return false;
                }
            }
            true
        });
        if stopped {
            return Err("Stopped. Nothing was added.".into());
        }
        if ended {
            break;
        }
        // One component that brings the reader down costs only itself.
        match (result, current) {
            (Err(reason), Some(name)) => {
                kit.skipped.push(Skipped { name: name.clone(), reason });
                done.insert(name);
                job.skip = std::mem::take(done);
            }
            (Err(reason), None) => return Err(reason),
            (Ok(()), _) => break,
        }
    }
    kit.items.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    if kit.items.is_empty() {
        let why = kit.skipped.first().map(|s| format!(" {}: {}", s.name, s.reason)).unwrap_or_default();
        return Err(format!("None of {}'s components can be drawn without a browser.{why}", kit.name));
    }
    Ok(kit)
}

/// Draws `code`, JSX that uses the kit's components, for a parent `width` pixels wide. Linked
/// components it needs are added to `kit`.
pub fn draw(sources: &Sources, kit: &mut Kit, code: &str, width: f64, open: bool, loose: bool) -> Result<Vec<Layer>, String> {
    let job = Job {
        kit: serde_json::to_value(sources).map_err(|e| e.to_string())?, shared: shared(sources), skip: BTreeSet::new(),
        jsx: Some(json!({ "code": code, "width": width, "open": open, "loose": loose })),
    };
    let mut drawn = None;
    run(&job, &mut |mut line| {
        drawn = serde_json::from_value::<Drawn>(line["drawn"].take()).ok();
        false
    })?;
    let drawn = drawn.ok_or("The kit reader gave no answer. Try again.")?;
    for used in drawn.uses {
        keep_atom(kit, used, false);
    }
    Ok(drawn.nodes)
}
