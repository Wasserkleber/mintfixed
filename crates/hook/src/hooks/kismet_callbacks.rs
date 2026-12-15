// Mechanical extraction from hook/src/hooks/mod.rs; detour behavior is unchanged.
use crate::{
    globals,
    ue::{self, FLinearColor, UObject},
};
use std::{cell::RefCell, collections::VecDeque, ffi::c_void, ptr::NonNull};

pub(super) unsafe extern "system" fn exec_get_mod_json(
    _context: *mut ue::UObject,
    stack: *mut ue::kismet::FFrame,
    _result: *mut c_void,
) {
    unsafe {
        let stack = stack.as_mut().unwrap();

        let _ctx: Option<&ue::UObject> = stack.arg();

        stack.most_recent_property_address = std::ptr::null();
        let ret: Option<ue::FString> = stack.arg();
        let ret_address = (stack.most_recent_property_address as *mut ue::FString)
            .as_mut()
            .unwrap();

        let json = serde_json::to_string(&globals().meta).unwrap();

        ret_address.clear();
        ret_address.extend_from_slice(&json.encode_utf16().chain([0]).collect::<Vec<_>>());

        std::mem::forget(ret);

        if !stack.code.is_null() {
            stack.code = stack.code.add(1);
        }
    }
}

pub(super) unsafe extern "system" fn exec_get_update_available(
    _context: *mut ue::UObject,
    stack: *mut ue::kismet::FFrame,
    _result: *mut c_void,
) {
    unsafe {
        let stack = stack.as_mut().unwrap();

        let _ctx: Option<&ue::UObject> = stack.arg();

        stack.arg::<bool>();
        let done_checking = &mut *(stack.most_recent_property_address as *mut bool);
        *done_checking = true;

        stack.arg::<bool>();
        let available = &mut *(stack.most_recent_property_address as *mut bool);
        *available = false;

        std::mem::forget(stack.arg::<ue::FString>());
        let version = &mut *(stack.most_recent_property_address as *mut ue::FString);
        *version = ue::FString::new();

        if !stack.code.is_null() {
            stack.code = stack.code.add(1);
        }
    }
}

const SESSION_CHECK_PREFIX: &str = "mintfixed.session.CheckKeepSession=";
const SESSION_CONTEXT_LIMIT: usize = 32;

#[derive(Default)]
struct SessionChecks(VecDeque<(usize, bool)>);

impl SessionChecks {
    fn record(&mut self, context: usize, keep: bool) -> bool {
        if let Some((_, previous)) = self.0.iter_mut().find(|(id, _)| *id == context) {
            if *previous == keep {
                return false;
            }
            *previous = keep;
            return true;
        }
        if self.0.len() == SESSION_CONTEXT_LIMIT {
            self.0.pop_front();
        }
        self.0.push_back((context, keep));
        true
    }
}

thread_local! {
    static SESSION_CHECKS: RefCell<SessionChecks> = RefCell::default();
}

fn session_check_result(message: &str) -> Option<bool> {
    let value = message.strip_prefix(SESSION_CHECK_PREFIX)?;
    if value.eq_ignore_ascii_case("true") {
        Some(true)
    } else if value.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

pub(super) unsafe extern "system" fn exec_print_string(
    _context: *mut ue::UObject,
    stack: *mut ue::kismet::FFrame,
    _result: *mut c_void,
) {
    unsafe {
        let stack = stack.as_mut().unwrap();

        let ctx: Option<NonNull<UObject>> = stack.arg();
        let string: ue::FString = stack.arg();
        let _print_to_screen: bool = stack.arg();
        let _print_to_log: bool = stack.arg();
        let _color: FLinearColor = stack.arg();
        let _duration: f32 = stack.arg();

        let units = string.as_slice();
        let message = String::from_utf16_lossy(units.strip_suffix(&[0]).unwrap_or(units));
        if let Some(keep) = session_check_result(&message) {
            let context = ctx.map_or(0, |p| p.as_ptr() as usize);
            if SESSION_CHECKS.with_borrow_mut(|checks| checks.record(context, keep)) {
                tracing::debug!(context, keep, "MI_SpawnMods.CheckKeepSession result");
            }
        } else {
            println!("PrintString({string})");
        }

        if !stack.code.is_null() {
            stack.code = stack.code.add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_check_messages_are_recognized_only_for_the_exact_marker() {
        assert_eq!(
            session_check_result("mintfixed.session.CheckKeepSession=true"),
            Some(true)
        );
        assert_eq!(
            session_check_result("mintfixed.session.CheckKeepSession=False"),
            Some(false)
        );
        assert_eq!(
            session_check_result("mintfixed.session.CheckKeepSession=other"),
            None
        );
        assert_eq!(session_check_result("true"), None);
    }

    #[test]
    fn session_check_trace_logs_transitions_per_context() {
        let mut checks = SessionChecks::default();
        assert!(checks.record(1, true));
        assert!(checks.record(2, false));
        assert!(!checks.record(1, true));
        assert!(!checks.record(2, false));
        assert!(checks.record(1, false));
        assert!(!checks.record(1, false));
        assert!(checks.record(1, true));
        for context in 3..=SESSION_CONTEXT_LIMIT + 2 {
            assert!(checks.record(context, true));
        }
        assert_eq!(checks.0.len(), SESSION_CONTEXT_LIMIT);
        assert!(checks.record(1, true));
    }
}
