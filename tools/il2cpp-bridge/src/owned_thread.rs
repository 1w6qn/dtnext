//! IL2CPP registrations owned by bridge-created threads. Existing game-thread
//! registrations are borrowed and must never be detached by the bridge.
use anyhow::{bail, Result};
#[cfg(any(test, target_os = "android"))]
use std::cell::RefCell;
use std::ffi::c_void;

type Ptr = *mut c_void;
type Current = unsafe extern "C" fn() -> Ptr;
type Attach = unsafe extern "C" fn(Ptr) -> Ptr;
type Detach = unsafe extern "C" fn(Ptr);

struct Registration {
    thread: usize,
    current: Current,
    detach: Detach,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let thread = self.thread as Ptr;
        // A foreign user may have explicitly detached/re-attached this OS
        // thread. Never detach its replacement registration or a stale pointer.
        if !thread.is_null() && unsafe { (self.current)() } == thread {
            unsafe { (self.detach)(thread) };
        }
    }
}

#[cfg(windows)]
pub(super) struct Scope {
    _owned: Option<Registration>,
    // Only the thread that registered with IL2CPP may detach itself.
    _same_thread: std::marker::PhantomData<std::rc::Rc<()>>,
}

#[cfg(windows)]
pub(super) fn scope(domain: Ptr, current: Current, attach: Attach, detach: Detach) -> Result<Scope> {
    if domain.is_null() {
        bail!("无法附着到空 IL2CPP domain");
    }
    let owned = if unsafe { current() }.is_null() {
        let thread = unsafe { attach(domain) };
        if thread.is_null() {
            bail!("il2cpp_thread_attach 返回空");
        }
        Some(Registration { thread: thread as usize, current, detach })
    } else {
        None
    };
    Ok(Scope { _owned: owned, _same_thread: std::marker::PhantomData })
}

#[cfg(any(test, target_os = "android"))]
thread_local! {
    static OWNED: RefCell<Option<Registration>> = const { RefCell::new(None) };
}

#[cfg(any(test, target_os = "android"))]
pub(super) fn attach(domain: Ptr, current: Current, attach: Attach, detach: Detach) -> Result<()> {
    if domain.is_null() {
        bail!("无法附着到空 IL2CPP domain");
    }
    if !unsafe { current() }.is_null() {
        return Ok(());
    }
    let thread = unsafe { attach(domain) };
    if thread.is_null() {
        bail!("il2cpp_thread_attach 返回空");
    }
    let retained = OWNED.try_with(|slot| -> Result<()> {
        let Ok(mut slot) = slot.try_borrow_mut() else {
            bail!("IL2CPP 线程注册正在重入");
        };
        if let Some(previous) = slot.as_mut() {
            // current() was null above, therefore this previous registration
            // was already detached externally. Its Drop must not detach again.
            previous.thread = 0;
        }
        *slot = Some(Registration {
            thread: thread as usize,
            current,
            detach,
        });
        Ok(())
    });
    match retained {
        Ok(Ok(())) => Ok(()),
        failure => {
            if unsafe { current() } == thread {
                unsafe { detach(thread) };
            }
            match failure {
                Ok(Err(error)) => Err(error),
                _ => bail!("桥线程正在退出，无法保留 IL2CPP 注册"),
            }
        }
    }
}
