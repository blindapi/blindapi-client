//! A task on a page, as [`Device::step`](crate::device::Device) takes it, and what a caller
//! asks of it between the steps and while one runs. Every answer is the library's own
//! ([`blindapi::Task`]); its sentences are for the person and go nowhere else.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::json;
use wasm_bindgen::prelude::*;
use zeroize::Zeroizing;

/// One thing the user asked for on a page ("Sign in to my Acme account."), with the vault it
/// may type from: what [`Device::step`] is one turn of. The loop's rules and the checks on
/// every action are the core's (`sdk/src/task.rs`).
#[wasm_bindgen]
pub struct Form {
    task: Rc<RefCell<blindapi::Task>>,
    /// Beside the task, which is not to be had while a step is under way.
    leaving: blindapi::Leaving,
}

impl Form {
    pub(crate) fn task(&self) -> Rc<RefCell<blindapi::Task>> {
        self.task.clone()
    }
}

#[wasm_bindgen]
impl Form {
    /// `vault` is JSON: `{"values": [[key, value], ...], "sites": {site: [domain, ...]}}`.
    /// `options` is JSON, every entry optional: `{"whole_page": bool, "allow": ["card", ...],
    /// "max_steps": n, "submit": bool}`.
    #[wasm_bindgen(constructor)]
    pub fn new(text: &str, vault_json: &str, options_json: &str) -> Result<Form, JsError> {
        let task = crate::task_with(text, vault_json, options_json)?;
        Ok(Form { leaving: task.leaving(), task: Rc::new(RefCell::new(task)) })
    }

    /// The kinds of vault value the task may use.
    pub fn allowed(&self) -> Vec<String> {
        self.task.borrow().scope().groups().map(|group| group.name().to_string()).collect()
    }

    /// Pages sent for this task so far.
    #[wasm_bindgen(getter)]
    pub fn sent(&self) -> usize {
        self.task.borrow().sent()
    }

    /// What the model said at the last step that opened, as JSON `{"labels", "actions"}`,
    /// or `undefined`. It stays on the device.
    pub fn said(&self) -> Option<String> {
        let task = self.task.borrow();
        let said = task.said()?;
        let actions: Vec<String> = said.actions.iter().map(|action| action.line()).collect();
        Some(json!({"labels": said.labels, "actions": actions}).to_string())
    }

    /// Before a press that sends a form is made: why it must not be, from what the probe says
    /// of its control now (`undefined` where it could not be looked at) and the `frames` the
    /// browser's driver says it is in, or `undefined` if it may be.
    #[wasm_bindgen(js_name = pressRefused)]
    pub fn press_refused(&self, action: &str, looked: Option<String>, frames: Option<Vec<String>>) -> Option<String> {
        self.task.borrow_mut().may_press(action, looked.as_deref(), frames).err().map(|refusal| refusal.reason().to_string())
    }

    /// What the browser said went wrong with the calls of the step before, each whole: it may
    /// repeat what was typed. What comes back is a line of each without that, for the person
    /// and for the next prompt.
    #[wasm_bindgen(js_name = browserErrors)]
    pub fn browser_errors(&self, errors: Vec<String>) -> Vec<String> {
        self.task.borrow_mut().browser_errors(errors)
    }

    /// Why the task has stopped, as a step's JSON words it, or `undefined` while it runs.
    pub fn stopped(&self) -> Option<String> {
        self.task.borrow().stopped().map(|ending| ending.json().to_string())
    }

    /// The second hold on where a value goes: why a request that takes the page or a frame of
    /// it to `url` may not go, by what it carries (`kind` is its `Content-Type`), or
    /// `undefined` if it may. It may be asked at any time, in the middle of a step too.
    #[wasm_bindgen(js_name = leaveRefused)]
    pub fn leave_refused(&self, url: &str, kind: Option<String>, body: Option<Vec<u8>>) -> Option<String> {
        let body = body.map(Zeroizing::new);
        let said = self.leaving.may_leave(url, kind.as_deref(), body.as_ref().map(|body| &body[..]));
        said.err().map(|refusal| refusal.reason().to_string())
    }

    /// What the task did that nobody asked for, a sentence each.
    pub fn notes(&self) -> Vec<String> {
        self.task.borrow().notes().to_vec()
    }

    /// What lies over what was to be pressed, in a sentence, or `undefined`.
    #[wasm_bindgen(js_name = inTheWay)]
    pub fn in_the_way(&self) -> Option<String> {
        self.task.borrow().in_the_way().map(str::to_string)
    }
}
