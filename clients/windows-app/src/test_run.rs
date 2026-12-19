//! One run on the real screen, in this app with the Windows client's own
//! backends: the setup's typed test, a typed request, and a request said
//! with the talk keys. A dry run plans and nothing acts. Drive, only after
//! the user allowed it in Settings, uses the real mouse and keyboard, and
//! every send, delete, pay or password step waits for the user's Allow.
//! Consent is the core gate's own question and consent file, the same as
//! the terminal client: the app only shows the question and passes on the
//! answer. Esc twice stops the run, and touching the mouse or keyboard
//! while it drives pauses it, as everywhere. The app's buddy hears the
//! brain's labels, what it says and where each step acts (`Event::Live`).

use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use freefall_client_core::consent::{self, Gate};
use freefall_client_core::protocol::Mode;
use freefall_client_core::runner::{self, AppRun, Drive, FAKE_TARGET, RunHooks, Speech};
use freefall_client_core::session::{ConfirmAsk, Live, LiveWatch};
use freefall_windows::win;

pub enum Event {
    /// A line of the run's output.
    Line(String),
    /// The consent question, word for word; the answer comes on the receiver.
    Ask(String),
    /// Drive mode wants to send, delete, pay or type a password: the step,
    /// as the brain describes it, and how long the user has. The answer
    /// comes on the receiver; none in time is a no.
    Confirm(String, Duration),
    /// The question got its answer (or none in time). Sent before the
    /// next screen is taken or the next step runs, so a window shown for
    /// the question can go.
    Answered,
    /// For the buddy: a label, a line said, or where the next step acts.
    Live(Live),
}

/// What the user asked for: typed, or a recording of their voice that the
/// brain turns into text.
pub enum Request {
    Text(String),
    Speech(Speech),
}

pub type Emit = Arc<dyn Fn(Event) + Send + Sync>;

/// A run of `request` against the brain at `url`: a dry run, or drive when
/// `drive` is true (the caller checked the user allowed it). `answers`: the
/// user's answers, to the consent question (true: accept) and in drive mode
/// to each confirmation (true: allow). A closed channel, or no answer within
/// `wait` (the consent question) or the brain's countdown (a confirmation),
/// is a no: no screen is sent, the step does not run.
pub fn run(
    url: &str,
    owner_token: Option<String>,
    request: &Request,
    drive: Option<u32>,
    answers: Receiver<bool>,
    wait: Option<Duration>,
    emit: Emit,
) -> Result<(), String> {
    let mut args = vec!["--brain", url, "--mode", "dry-run"];
    if let Request::Text(text) = request {
        args.extend(["--text", text]);
    }
    let seconds = drive.map(|s| s.to_string());
    if let Some(s) = &seconds {
        args.extend(["--seconds", s.as_str()]);
    } else if let Request::Speech(_) = request {
        // The task's time starts when the recording is sent and includes
        // turning it into text, slower the first time a local model loads.
        args.extend(["--seconds", "60"]);
    }
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    // The terminal's parser refuses drive: the app asks for drive itself,
    // through the core's drive entry, which only it calls.
    let mut a = runner::parse_args(&args)?;
    if a.mode != Mode::DryRun {
        return Err("a run starts from dry-run".into());
    }
    if drive.is_some() {
        a.mode = Mode::Drive;
    }
    win::init()?;
    let backends = win::backends(None, false)?;
    let monitor = win::monitor::Monitor::start()?;
    let answers = Rc::new(answers);
    let ask_emit = emit.clone();
    let consent_answers = answers.clone();
    let ask: consent::Ask = Box::new(move |question: &str| {
        let answers = &consent_answers;
        // A click left over from an earlier question never answers this one.
        while answers.try_recv().is_ok() {}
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
    let confirm_emit = emit.clone();
    let live_emit = emit.clone();
    let output = move |line| emit(Event::Line(line));
    let name = freefall_windows::CLIENT_NAME;
    let drive = drive.map(|_| {
        let confirm: ConfirmAsk = Box::new(move |summary: &str, wait: Duration| {
            while answers.try_recv().is_ok() {}
            confirm_emit(Event::Confirm(summary.to_string(), wait));
            let allowed = answers.recv_timeout(wait).unwrap_or(false);
            confirm_emit(Event::Answered);
            allowed
        });
        Drive { confirm }
    });
    let speech = match request {
        Request::Speech(s) => Some(s),
        Request::Text(_) => None,
    };
    let live: LiveWatch = Box::new(move |l| live_emit(Event::Live(l)));
    let app = AppRun {
        speech,
        drive,
        live: Some(live),
    };
    runner::run_app_with_output(name, &a, backends, hooks, app, output)
}

/// The Windows client's own line about what is shared and how to stop,
/// without its advice for a terminal this app does not have.
fn sharing(a: &runner::Args) -> String {
    freefall_windows::disclosure(a).replace(", or close this terminal to stop", "")
}
