//! UI-thread command bridge for the loopback test control surface.
//!
//! HTTP worker threads post `WM_TEST_COMMAND` with a numeric request id; the UI thread
//! removes the pending request, executes it against `UiState` and signals completion.
//! Every request runs serially on the UI thread, so state snapshots and semantic actions
//! never race with painting or background polling.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::semantic::{self, TestError};
use super::WM_TEST_COMMAND;

pub const UI_TIMEOUT: Duration = Duration::from_millis(2000);

#[derive(Clone)]
pub enum TestCommand {
    State,
    Action(Value),
}

struct PendingState {
    response: Option<Result<Value, TestError>>,
}

struct Pending {
    command: TestCommand,
    state: Mutex<PendingState>,
    cv: Condvar,
}

pub struct TestBridge {
    hwnd: AtomicUsize,
    stopped: AtomicBool,
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, Arc<Pending>>>,
}

static BRIDGE: OnceLock<Arc<TestBridge>> = OnceLock::new();

fn global_cell() -> &'static OnceLock<Arc<TestBridge>> {
    &BRIDGE
}

pub(super) fn global() -> Option<Arc<TestBridge>> {
    global_cell().get().cloned()
}

/// Hidden main window handle for UI-thread messages, if the bridge is installed.
pub(super) fn main_hwnd() -> Option<HWND> {
    global().and_then(|b| {
        let raw = b.hwnd.load(Ordering::SeqCst) as HWND;
        if raw.is_null() { None } else { Some(raw) }
    })
}

/// Install (once per process) the bridge bound to the hidden main window.
pub fn install(hwnd: HWND) -> Arc<TestBridge> {
    let cell = global_cell();
    if let Some(existing) = cell.get() {
        existing.hwnd.store(hwnd as usize, Ordering::SeqCst);
        existing.stopped.store(false, Ordering::SeqCst);
        return existing.clone();
    }
    let bridge = Arc::new(TestBridge {
        hwnd: AtomicUsize::new(hwnd as usize),
        stopped: AtomicBool::new(false),
        next_id: AtomicU64::new(1),
        pending: Mutex::new(HashMap::new()),
    });
    let _ = cell.set(bridge.clone());
    bridge
}

impl TestBridge {
    fn remove_pending(&self, id: u64) {
        if let Ok(mut map) = self.pending.lock() {
            map.remove(&id);
        }
    }

    pub fn post(&self, command: TestCommand) -> Result<Value, TestError> {
        if self.stopped.load(Ordering::SeqCst) {
            return Err(TestError::ui_timeout());
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let slot = Arc::new(Pending {
            command,
            state: Mutex::new(PendingState { response: None }),
            cv: Condvar::new(),
        });
        {
            let mut map = match self.pending.lock() {
                Ok(g) => g,
                Err(_) => return Err(TestError::internal()),
            };
            map.insert(id, Arc::clone(&slot));
        }
        let hwnd = self.hwnd.load(Ordering::SeqCst) as HWND;
        let posted = unsafe { PostMessageW(hwnd, WM_TEST_COMMAND, id as usize, 0) };
        if posted == 0 {
            self.remove_pending(id);
            return Err(TestError::ui_timeout());
        }
        let deadline = Instant::now() + UI_TIMEOUT;
        let mut guard = match slot.state.lock() {
            Ok(g) => g,
            Err(_) => {
                self.remove_pending(id);
                return Err(TestError::internal());
            }
        };
        loop {
            if let Some(result) = guard.response.take() {
                return result;
            }
            if self.stopped.load(Ordering::SeqCst) {
                drop(guard);
                self.remove_pending(id);
                return Err(TestError::ui_timeout());
            }
            let now = Instant::now();
            if now >= deadline {
                drop(guard);
                self.remove_pending(id);
                return Err(TestError::ui_timeout());
            }
            let wait = deadline.saturating_duration_since(now);
            let (next_guard, timed) = match slot.cv.wait_timeout(guard, wait) {
                Ok(pair) => pair,
                Err(_) => {
                    self.remove_pending(id);
                    return Err(TestError::internal());
                }
            };
            guard = next_guard;
            if timed.timed_out() && guard.response.is_none() {
                drop(guard);
                self.remove_pending(id);
                return Err(TestError::ui_timeout());
            }
        }
    }
}

/// UI-thread entry for `WM_TEST_COMMAND`. Executes the pending request and wakes waiter.
pub(super) fn handle_command(state: &mut super::super::UiState, request_id: u64) {
    let Some(bridge) = global() else {
        return;
    };
    let pending = {
        let mut map = match bridge.pending.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        map.remove(&request_id)
    };
    // Unknown id (timed out / stale message): late responses are discarded.
    let Some(pending) = pending else {
        return;
    };
    let result = match &pending.command {
        TestCommand::State => semantic::state_snapshot(state),
        TestCommand::Action(body) => semantic::handle_action(state, body),
    };
    if let Ok(mut guard) = pending.state.lock() {
        guard.response = Some(result);
        pending.cv.notify_all();
    }
}

/// Called from `WM_DESTROY`: fail every waiter immediately so HTTP threads return 503.
pub(super) fn on_destroy() {
    let Some(bridge) = global() else {
        return;
    };
    bridge.stopped.store(true, Ordering::SeqCst);
    let pending: Vec<Arc<Pending>> = match bridge.pending.lock() {
        Ok(mut map) => {
            let all = map.values().cloned().collect();
            map.clear();
            all
        }
        Err(_) => Vec::new(),
    };
    for slot in pending {
        if let Ok(mut guard) = slot.state.lock() {
            if guard.response.is_none() {
                guard.response = Some(Err(TestError::ui_timeout()));
            }
        }
        slot.cv.notify_all();
    }
}

