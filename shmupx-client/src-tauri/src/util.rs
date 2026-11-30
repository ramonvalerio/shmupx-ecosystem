use std::sync::{Mutex, MutexGuard};

pub(crate) fn travar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(windows)]
pub(crate) const SEM_JANELA: u32 = 0x0800_0000;
#[cfg(windows)]
pub(crate) const ABAIXO_DO_NORMAL: u32 = 0x0000_4000;
