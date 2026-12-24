//! Runs a Paper component's code. The interpreter has no files, network or clock, and stops
//! code that runs too long.

use std::pin::pin;
use std::rc::Rc;
use std::task::{Context as Task, Poll, Waker};
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

use boa_engine::context::{ContextBuilder, HostHooks};
use boa_engine::{Context, Script, Source};
use serde_json::Value;

const PRELUDE: &str = include_str!("prelude.js");
/// How long all the components of one paste may run together.
const TIME: Duration = Duration::from_secs(4);
/// Steps between two looks at the clock.
const STEPS: u32 = 20_000;
const LOOPS: u64 = 1_000_000;
const CALLS: usize = 256;

struct Utc;

impl HostHooks for Utc {
    fn local_timezone_offset_seconds(&self, _: i64) -> i32 {
        0
    }
}

pub struct Interpreter {
    context: Context,
    spent: Duration,
}

impl Interpreter {
    pub fn new() -> Result<Self, String> {
        let mut context = ContextBuilder::new().host_hooks(Rc::new(Utc)).build().map_err(|e| e.to_string())?;
        let limits = context.runtime_limits_mut();
        limits.set_loop_iteration_limit(LOOPS);
        limits.set_recursion_limit(CALLS);
        let mut new = Self { context, spent: Duration::ZERO };
        new.eval(&format!("globalThis.$draw = {PRELUDE}"))?;
        Ok(new)
    }

    /// Draws one component. `request` holds its compiled `code`, its id as `component`, the
    /// `imports` and `tokens` the code refers to by index, the `props` (`{$layers: […]}` for a
    /// filled slot), the `slots` that take a list, and `instance`, `seed` and `now` for
    /// repeatable randomness and dates.
    ///
    /// The result is a list of `host` elements, `instance`s of other components, `text`,
    /// `slot`s and the `layer`s that fill them.
    pub fn draw(&mut self, request: &Value) -> Result<Value, String> {
        let json = self.eval(&format!("$draw({request})"))?;
        serde_json::from_str(&json).map_err(|e| e.to_string())
    }

    fn eval(&mut self, source: &str) -> Result<String, String> {
        let start = Instant::now();
        let left = TIME.saturating_sub(self.spent);
        // Code that was stopped midway leaves the interpreter unusable, so nothing runs after it.
        if left.is_zero() {
            return Err("ran too long".into());
        }
        let script = Script::parse(Source::from_bytes(source), None, &mut self.context).map_err(|e| e.to_string())?;
        let result = {
            let mut run = pin!(script.evaluate_async_with_budget(&mut self.context, STEPS));
            let mut task = Task::from_waker(Waker::noop());
            loop {
                match run.as_mut().poll(&mut task) {
                    Poll::Ready(result) => break result.map(|v| v.as_string().map(|s| s.to_std_string_escaped()).unwrap_or_default()).map_err(|e| e.to_string()),
                    Poll::Pending if start.elapsed() > left => break Err("ran too long".into()),
                    Poll::Pending => {}
                }
            }
        };
        self.spent += start.elapsed();
        result
    }
}
