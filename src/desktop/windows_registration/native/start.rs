//! Single-use COM operation in the signed Windows setup receiver. Only the
//! original RunEx interface and a matching live service can confirm success.
use super::*;
use crate::desktop::store::Location;
use std::time::Duration;
use windows_sys::Win32::System::RemoteDesktop::{
    WTSActive, WTSFreeMemory, WTSGetActiveConsoleSessionId, WTSQuerySessionInformationW,
    WTSSessionInfo, WTSINFOW, WTS_CURRENT_SERVER_HANDLE,
};

const CONSOLE: &str = "The active Windows console must belong to this user.";

fn field(s: &[u16]) -> Result<String> {
    let n = s.iter().position(|v| *v == 0).context(CONSOLE)?;
    let text = String::from_utf16(&s[..n])?;
    ensure!(!text.is_empty() && !text.contains('\\'), CONSOLE);
    Ok(text)
}

fn user(info: &WTSINFOW, id: u32) -> Result<String> {
    ensure!(
        (1..=i32::MAX as u32).contains(&id)
            && info.SessionId == id
            && info.State == WTSActive
            && info.LogonTime > 0,
        CONSOLE
    );
    Ok(format!(
        r"{}\{}",
        field(&info.Domain)?,
        field(&info.UserName)?
    ))
}

pub(in crate::desktop::windows_registration) fn console() -> Result<(u32, i64)> {
    // SAFETY: the OS supplies the active physical console, with u32::MAX
    // during transitions. No user-supplied ID or alternate session is used.
    let id = unsafe { WTSGetActiveConsoleSessionId() };
    ensure!((1..=i32::MAX as u32).contains(&id), CONSOLE);
    let mut buffer = ptr::null_mut();
    let mut bytes = 0;
    // SAFETY: both outputs live through the call. On success copy the fixed
    // WTSINFO record before releasing the allocation, including on bad size.
    let ok = unsafe {
        WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            id,
            WTSSessionInfo,
            &mut buffer,
            &mut bytes,
        )
    };
    ensure!(ok != 0 && !buffer.is_null(), CONSOLE);
    let info = unsafe {
        let copy = (bytes as usize == size_of::<WTSINFOW>())
            .then(|| ptr::read_unaligned(buffer.cast::<WTSINFOW>()));
        WTSFreeMemory(buffer.cast());
        copy
    }
    .context(CONSOLE)?;
    ensure!(
        resolve_sid(&user(&info, id)?)? == crate::host::token::user_sid()?
            && unsafe { WTSGetActiveConsoleSessionId() } == id,
        CONSOLE
    );
    Ok((id, info.LogonTime))
}

pub(in crate::desktop::windows_registration) fn run(
    location: &Location,
    preview: &Value,
    sid: &str,
    session: u32,
    verify: impl Fn() -> Result<()>,
) -> Result<Value> {
    let until = Instant::now() + Duration::from_secs(12);
    let plan = Plan::parse(
        &json!({"schema":1,"operation":"status","plan":preview}),
        sid,
    )?;
    let wanted = plan.shape(crate::host::spawn::command_line(&plan.argv[1..])?);
    ensure!(
        plan.argv.len() == 7 && plan.configuration == location.configuration,
        "Only the existing passive task can be started."
    );
    let _lock = Lock::acquire(sid)?;
    let mut fence = || {
        verify()?;
        ensure!(
            Instant::now() < until,
            "Windows service start deadline expired."
        );
        Ok(())
    };
    fence()?;
    let _apartment = Apartment::new()?;
    // SAFETY: COM is initialized on this thread. Connect only to the local
    // scheduler using the unmodified token of this signed receiver.
    let native = unsafe {
        let scheduler: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        scheduler.Connect(
            &VARIANT::default(),
            &VARIANT::default(),
            &VARIANT::default(),
            &VARIANT::default(),
        )?;
        Native {
            folder: scheduler.GetFolder(&BSTR::from("\\"))?,
            scheduler,
        }
    };
    let mut started = instances::start_in_session(
        &native, location, &plan, &wanted, until, session, &mut fence,
    )?;
    loop {
        ensure!(
            Instant::now() < until,
            "Start unconfirmed. Inspect Windows service status."
        );
        if let Some(running) = started.poll(location, &plan, until)? {
            running.readiness(location, &plan, until)?;
            running.image_files_current()?;
            instances::check_original_selection(
                &native, &plan, &wanted, &running, until, &mut fence,
            )?;
            let (epoch, generation) = running.scope();
            return Ok(
                json!({"instance":started.id(),"epoch":epoch,"generation":generation,"session":session}),
            );
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_current_interactive_sign_in_can_select_the_task() {
        let mut info = WTSINFOW {
            SessionId: 3,
            State: WTSActive,
            LogonTime: 123,
            ..Default::default()
        };
        info.UserName[..4].copy_from_slice(&[116, 101, 115, 116]);
        info.Domain[..2].copy_from_slice(&[80, 67]);
        assert_eq!(user(&info, 3).unwrap(), r"PC\test");
        assert!(user(&info, 4).is_err());
        info.State = windows_sys::Win32::System::RemoteDesktop::WTSDisconnected;
        assert!(user(&info, 3).is_err());
        info.State = WTSActive;
        info.UserName.fill(65);
        assert!(user(&info, 3).is_err());
        info.UserName.fill(0);
        assert!(user(&info, 3).is_err());
        info.SessionId = 0;
        assert!(user(&info, 0).is_err());
    }

    #[test]
    #[ignore = "requires the test user to own the active Windows console"]
    fn verify_console_read_only() {
        let (session, logon) = console().unwrap();
        assert!(session > 0 && logon > 0);
        assert_eq!(console().unwrap(), (session, logon));
    }
}
