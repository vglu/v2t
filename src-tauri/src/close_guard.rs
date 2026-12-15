//! Closing the window while work goes on (card 97): the page is asked, and the
//! window must close even if the page never answers.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The page has this long to say that the question is on the screen.
pub const PAGE_SILENCE: Duration = Duration::from_secs(3);
/// A second close this soon after the first one is not asked about.
pub const SECOND_CLOSE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy)]
pub enum CloseEvent {
    /// The close button, Alt+F4 and the like.
    CloseRequested { has_work: bool },
    /// The page says the question is on the screen.
    QuestionShown,
    /// The person answered: "Stay" or "Stop and close".
    Answered,
    /// `PAGE_SILENCE` has passed since a close was held.
    SilenceElapsed,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CloseAction {
    /// Let the window close.
    Pass,
    /// Hold the window and ask the page.
    Ask,
    /// Cancel everything and close, with no question.
    Force,
    /// Nothing to do.
    Nothing,
}

#[derive(Default)]
pub struct CloseState {
    /// When the close now waiting for an answer was held.
    held_at: Option<Instant>,
    /// The page has said that the question is on the screen.
    shown: bool,
}

pub fn decide(state: &mut CloseState, now: Instant, event: CloseEvent) -> CloseAction {
    let since_held = state.held_at.map(|held| now.saturating_duration_since(held));
    let (next, action) = match event {
        CloseEvent::CloseRequested { has_work: false } => (CloseState::default(), CloseAction::Pass),
        CloseEvent::CloseRequested { has_work: true } => {
            if since_held.is_some_and(|since| since < SECOND_CLOSE) {
                (CloseState::default(), CloseAction::Force)
            } else {
                let held = CloseState { held_at: Some(now), shown: false };
                (held, CloseAction::Ask)
            }
        }
        CloseEvent::QuestionShown => {
            state.shown = state.held_at.is_some();
            return CloseAction::Nothing;
        }
        CloseEvent::Answered => (CloseState::default(), CloseAction::Nothing),
        CloseEvent::SilenceElapsed => {
            // A shown question waits for the person as long as it takes.
            if !state.shown && since_held.is_some_and(|since| since >= PAGE_SILENCE) {
                (CloseState::default(), CloseAction::Force)
            } else {
                return CloseAction::Nothing;
            }
        }
    };
    *state = next;
    action
}

/// The state of the one window, shared by its events and the page's answers.
#[derive(Default)]
pub struct CloseGuard(Mutex<CloseState>);

impl CloseGuard {
    pub fn on(&self, event: CloseEvent) -> CloseAction {
        decide(&mut self.0.lock().unwrap(), Instant::now(), event)
    }
}

/// Text typed into a record and not saved yet (card 154): the close of the
/// window and the exit of the app wait for the page to save it, but never for
/// long.
#[derive(Default)]
struct Edits {
    pending: bool,
    /// The hold that is on now; `None` when nothing is held.
    held: Option<Held>,
    holds: u64,
    /// When the page last could not save.
    failed: Option<Instant>,
}

struct Held {
    id: u64,
    /// The exit code when the app is to exit, not only the window to close.
    exit: Option<i32>,
}

/// A close this soon after a failed save is the second press of a double click.
const DOUBLE_CLICK: Duration = Duration::from_secs(1);

/// What to do with a close or an exit that was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// Nothing to wait for.
    Pass,
    /// Hold it, ask the page to save, give up after [`PAGE_SILENCE`].
    Start(u64),
    /// Hold it: the page has been asked already.
    Wait,
}

/// What to do when the wait is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Release {
    Stay,
    Close,
    Exit(i32),
}

#[derive(Default)]
pub struct EditsGuard(Mutex<Edits>);

impl EditsGuard {
    fn edits(&self) -> std::sync::MutexGuard<'_, Edits> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn set_pending(&self, pending: bool) {
        self.edits().pending = pending;
    }

    pub fn on_close(&self) -> Hold {
        self.ask(None, Instant::now())
    }

    /// The app is asked to exit, with or without its window being closed.
    pub fn on_exit(&self, code: i32) -> Hold {
        self.ask(Some(code), Instant::now())
    }

    fn ask(&self, exit: Option<i32>, now: Instant) -> Hold {
        let mut edits = self.edits();
        if let Some(held) = &mut edits.held {
            held.exit = held.exit.or(exit);
            return Hold::Wait;
        }
        if edits
            .failed
            .is_some_and(|at| now.saturating_duration_since(at) < DOUBLE_CLICK)
        {
            return Hold::Wait;
        }
        if !edits.pending {
            return Hold::Pass;
        }
        edits.holds += 1;
        let id = edits.holds;
        edits.held = Some(Held { id, exit });
        Hold::Start(id)
    }

    /// The page has tried to save. After a failure the window stays, so that
    /// the person sees what was not saved; the next close is not held.
    pub fn on_saved(&self, saved: bool) -> Release {
        let mut edits = self.edits();
        let Some(held) = edits.held.take() else {
            return Release::Stay;
        };
        edits.pending = false;
        if saved {
            held.release()
        } else {
            edits.failed = Some(Instant::now());
            Release::Stay
        }
    }

    /// `PAGE_SILENCE` has passed since the hold `hold`.
    pub fn on_silence(&self, hold: u64) -> Release {
        let mut edits = self.edits();
        let Some(held) = edits.held.take_if(|held| held.id == hold) else {
            return Release::Stay;
        };
        edits.pending = false;
        held.release()
    }
}

impl Held {
    fn release(self) -> Release {
        self.exit.map_or(Release::Close, Release::Exit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CloseAction::{Ask, Force, Nothing, Pass};
    use CloseEvent::{Answered, QuestionShown, SilenceElapsed};

    const WORK: CloseEvent = CloseEvent::CloseRequested { has_work: true };
    const IDLE: CloseEvent = CloseEvent::CloseRequested { has_work: false };

    /// Plays the events at the given seconds after one start.
    fn play(events: &[(u64, CloseEvent)]) -> Vec<CloseAction> {
        let start = Instant::now();
        let mut state = CloseState::default();
        events
            .iter()
            .map(|&(second, event)| decide(&mut state, start + Duration::from_secs(second), event))
            .collect()
    }

    #[test]
    fn with_no_work_the_window_closes_at_once() {
        assert_eq!(play(&[(0, IDLE)]), [Pass]);
    }

    #[test]
    fn the_first_close_at_work_asks() {
        assert_eq!(play(&[(0, WORK)]), [Ask]);
    }

    #[test]
    fn a_second_close_soon_closes_without_asking() {
        assert_eq!(play(&[(0, WORK), (1, QuestionShown), (4, WORK)]), [Ask, Nothing, Force]);
    }

    #[test]
    fn a_second_close_much_later_asks_again() {
        assert_eq!(play(&[(0, WORK), (1, QuestionShown), (6, WORK)]), [Ask, Nothing, Ask]);
    }

    #[test]
    fn a_silent_page_does_not_hold_the_window() {
        assert_eq!(play(&[(0, WORK), (3, SilenceElapsed)]), [Ask, Force]);
    }

    #[test]
    fn a_question_on_the_screen_waits_for_the_person() {
        assert_eq!(
            play(&[(0, WORK), (1, QuestionShown), (3, SilenceElapsed)]),
            [Ask, Nothing, Nothing]
        );
    }

    #[test]
    fn stay_starts_over() {
        assert_eq!(
            play(&[(0, WORK), (1, Answered), (2, WORK), (3, SilenceElapsed), (5, SilenceElapsed)]),
            // The timer of the first close says nothing about the second one.
            [Ask, Nothing, Ask, Nothing, Force]
        );
    }

    /// Card 154: text typed and not yet saved holds the window for the page.
    #[test]
    fn with_nothing_typed_neither_the_window_nor_the_exit_is_held() {
        let edits = EditsGuard::default();
        assert_eq!(edits.on_close(), Hold::Pass);
        edits.set_pending(true);
        edits.set_pending(false);
        assert_eq!(edits.on_close(), Hold::Pass);
        assert_eq!(edits.on_exit(0), Hold::Pass);
    }

    fn started(hold: Hold) -> u64 {
        match hold {
            Hold::Start(id) => id,
            other => panic!("not held anew: {other:?}"),
        }
    }

    #[test]
    fn typed_text_holds_the_window_until_it_is_saved() {
        let edits = EditsGuard::default();
        edits.set_pending(true);
        let held = started(edits.on_close());
        assert_eq!(edits.on_saved(true), Release::Close);
        assert_eq!(edits.on_close(), Hold::Pass);
        assert_eq!(edits.on_silence(held), Release::Stay, "the hold is over");
    }

    #[test]
    fn a_second_close_while_the_page_saves_waits_too() {
        let edits = EditsGuard::default();
        edits.set_pending(true);
        started(edits.on_close());
        assert_eq!(edits.on_close(), Hold::Wait);
        assert_eq!(edits.on_close(), Hold::Wait);
        assert_eq!(edits.on_saved(true), Release::Close);
    }

    #[test]
    fn text_that_could_not_be_saved_keeps_the_window_once() {
        let edits = EditsGuard::default();
        edits.set_pending(true);
        started(edits.on_close());
        assert_eq!(edits.on_close(), Hold::Wait);
        assert_eq!(edits.on_saved(false), Release::Stay);
        let failed = Instant::now();
        // The second press of a double click is not a second close.
        assert_eq!(edits.ask(None, failed), Hold::Wait);
        assert_eq!(
            edits.ask(None, failed + DOUBLE_CLICK),
            Hold::Pass,
            "a deliberate close is not held"
        );
    }

    #[test]
    fn a_silent_page_does_not_hold_typed_text() {
        let edits = EditsGuard::default();
        edits.set_pending(true);
        let held = started(edits.on_close());
        assert_eq!(edits.on_silence(held), Release::Close);
        assert_eq!(edits.on_saved(true), Release::Stay, "too late: the window is closing");
    }

    #[test]
    fn typed_text_holds_an_exit_that_comes_without_a_close() {
        let edits = EditsGuard::default();
        edits.set_pending(true);
        started(edits.on_exit(0));
        assert_eq!(edits.on_exit(0), Hold::Wait);
        assert_eq!(edits.on_saved(true), Release::Exit(0));
        assert_eq!(edits.on_exit(0), Hold::Pass);

        edits.set_pending(true);
        let held = started(edits.on_exit(3));
        assert_eq!(edits.on_silence(held), Release::Exit(3));
    }

    #[test]
    fn an_exit_asked_while_a_close_waits_exits() {
        let edits = EditsGuard::default();
        edits.set_pending(true);
        started(edits.on_close());
        assert_eq!(edits.on_exit(0), Hold::Wait);
        assert_eq!(edits.on_close(), Hold::Wait);
        assert_eq!(edits.on_saved(true), Release::Exit(0));
    }

    #[test]
    fn work_that_ended_while_asked_lets_the_window_close() {
        assert_eq!(play(&[(0, WORK), (1, IDLE), (3, SilenceElapsed)]), [Ask, Pass, Nothing]);
    }
}
