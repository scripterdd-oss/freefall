//! One dry run on the real screen, run in this app with the Windows
//! client's own backends: the setup's typed test, and a request said with
//! the talk keys. The brain plans and nothing acts. Consent is the core
//! gate's own question and consent file, the same as the terminal client:
//! the app only shows the question and passes on the answer. Esc twice
//! stops the run, as everywhere.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use freefall_client_core::consent::{self, Gate};
use freefall_client_core::protocol::Mode;
use freefall_client_core::runner::{self, FAKE_TARGET, RunHooks, Speech};
use freefall_windows::win;

pub enum Event {
    /// A line of the run's output.
    Line(String),
    /// The consent question, word for word; the answer comes on the receiver.
    Ask(String),
    /// The question got its answer (or none in time). Sent before the
    /// first screen is taken, so a window shown for the question can go.
    Answered,
}

/// What the user asked for: typed, or a recording of their voice that the
/// brain turns into text.
pub enum Request {
    Text(String),
    Speech(Speech),
}

pub type Emit = Arc<dyn Fn(Event) + Send + Sync>;

/// A dry run of `request` against the brain at `url`. `answers`: the user's
/// answer to the consent question (true: accept). A closed channel, or no
/// answer within `wait`, is a no, so no screen is sent.
pub fn dry_run(
    url: &str,
    owner_token: Option<String>,
    request: &Request,
    answers: Receiver<bool>,
    wait: Option<Duration>,
    emit: Emit,
) -> Result<(), String> {
    let mut args = vec!["--brain", url, "--mode", "dry-run"];
    match request {
        Request::Text(text) => args.extend(["--text", text]),
        // The task's time starts when the recording is sent and includes
        // turning it into text, slower the first time a local model loads.
        Request::Speech(_) => args.extend(["--seconds", "60"]),
    }
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let a = runner::parse_args(&args)?;
    if a.mode != Mode::DryRun {
        return Err("the setup's test is a dry run only".into());
    }
    win::init()?;
    let backends = win::backends(None, false)?;
    let monitor = win::monitor::Monitor::start()?;
    let ask_emit = emit.clone();
    let ask: consent::Ask = Box::new(move |question: &str| {
        ask_emit(Event::Ask(question.to_string()));
        // The gate reads an empty answer as yes and "n" as no.
        let answer = match wait {
            Some(wait) => answers.recv_timeout(wait),
            None => answers.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        ask_emit(Event::Answered);
        match answer {
            Ok(true) => Some(String::new()),
            Ok(false) => Some("n".into()),
            Err(_) => None,
        }
    });
    let hooks = RunHooks {
        target: FAKE_TARGET,
        user_events: Box::new(move || monitor.drain()),
        consent: Some(Gate::new(consent::default_path(), false, ask).sharing(sharing(&a))),
        owner_token,
    };
    let output = move |line| emit(Event::Line(line));
    match request {
        Request::Text(_) => runner::run_with_output(freefall_windows::CLIENT_NAME, &a, backends, hooks, output),
        Request::Speech(speech) => {
            runner::run_speech_with_output(freefall_windows::CLIENT_NAME, &a, backends, hooks, speech, output)
        }
    }
}

/// The Windows client's own line about what is shared and how to stop,
/// without its advice for a terminal this app does not have.
fn sharing(a: &runner::Args) -> String {
    freefall_windows::disclosure(a).replace(", or close this terminal to stop", "")
}
