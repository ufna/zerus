//! Fixture observer for one production Windows `hgs send` child. A hardware
//! breakpoint records its Paste and SendKeys frames at WriteFile, without
//! changing the executable, the session host, or the agent. The first Enter
//! holds the child while a passive attach captures the pane's current repaint.

#[cfg(all(windows, target_arch = "x86_64"))]
fn main() -> std::io::Result<std::process::ExitCode> {
    witness::run()
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn main() {
    eprintln!("windows_send_witness needs x64 Windows");
    std::process::exit(2);
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod witness {
    use serde_json::{json, Value};
    use std::{
        collections::HashMap,
        env, fs, io,
        mem::size_of,
        os::windows::{
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::CommandExt,
        },
        path::{Path, PathBuf},
        process::{Command, ExitCode, Stdio},
        thread,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, DBG_CONTINUE, DBG_EXCEPTION_NOT_HANDLED, EXCEPTION_BREAKPOINT,
            EXCEPTION_SINGLE_STEP, HANDLE, INVALID_HANDLE_VALUE,
        },
        System::{
            Diagnostics::{Debug::*, ToolHelp::*},
            LibraryLoader::{
                GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW, GetProcAddress,
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            },
            Threading::{CREATE_NO_WINDOW, DEBUG_ONLY_THIS_PROCESS},
        },
    };

    pub(super) fn run() -> io::Result<ExitCode> {
        let mut args = env::args_os().skip(1);
        let trace = PathBuf::from(
            args.next()
                .ok_or_else(|| io::Error::other("missing trace path"))?,
        );
        let attach = args
            .next()
            .and_then(|arg| arg.into_string().ok())
            .ok_or_else(|| io::Error::other("missing pane attach request"))?;
        let snapshot = EnterSnapshot {
            cli: PathBuf::from(
                args.next()
                    .ok_or_else(|| io::Error::other("missing hgs executable"))?,
            ),
            attach: serde_json::from_str(&attach)?,
            output: trace.with_extension("pre-enter.json"),
        };
        let command: Vec<_> = args.collect();
        if command.len() != 3 || command[0] != "send" || command[2] != "--json" {
            return Err(io::Error::other("expected hgs send SESSION --json"));
        }
        let mut child = Command::new(&snapshot.cli)
            .args(command)
            .creation_flags(DEBUG_ONLY_THIS_PROCESS | CREATE_NO_WINDOW)
            .spawn()?;
        let writes = observe(child.id(), child.as_raw_handle(), &snapshot)?;
        fs::write(trace, serde_json::to_vec(&writes)?)?;
        Ok(ExitCode::from(child.wait()?.code().unwrap_or(1) as u8))
    }

    struct EnterSnapshot {
        cli: PathBuf,
        attach: Value,
        output: PathBuf,
    }

    impl EnterSnapshot {
        fn capture(&self, frame: &Value, deadline: Instant) -> io::Result<()> {
            if frame["target"] != self.attach["target"] {
                return Err(io::Error::other("Enter did not target the recorded pane"));
            }
            // Attach to the same pane, run and size as the continuous recorder.
            // The host queues a complete repaint under its screen lock before
            // draining output. Detach without ever sending input or resizing.
            let mut child = Command::new(&self.cli)
                .args([
                    "__host",
                    "attach",
                    &self.attach.to_string(),
                    r#"[{"detach":true}]"#,
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(fs::File::create(&self.output)?)
                .spawn()?;
            let until = deadline.min(Instant::now() + Duration::from_secs(5));
            while Instant::now() < until {
                if let Some(status) = child.try_wait()? {
                    return if status.success() {
                        Ok(())
                    } else {
                        Err(io::Error::other(format!("Enter snapshot exited {status}")))
                    };
                }
                thread::sleep(Duration::from_millis(10));
            }
            let _ = child.kill();
            let _ = child.wait();
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Enter snapshot timed out",
            ))
        }
    }

    // Use the actual export's containing DLL: kernel32 can forward WriteFile
    // to KernelBase. Resolve its offset against the child's module, even if
    // the loader put that DLL at another address.
    fn write_file_address(pid: u32) -> io::Result<u64> {
        let mut name = [0u16; 260];
        let mut module = std::ptr::null_mut();
        let local = unsafe {
            let kernel = GetModuleHandleW(windows_sys::core::w!("kernel32.dll"));
            let address = GetProcAddress(kernel, c"WriteFile".as_ptr().cast())
                .ok_or_else(io::Error::last_os_error)? as usize;
            if GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                address as *const u16,
                &mut module,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            address
        };
        let count = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) };
        if count == 0 || count as usize == name.len() {
            return Err(io::Error::other("cannot name the WriteFile module"));
        }
        let name = String::from_utf16_lossy(&name[..count as usize]);
        let leaf = Path::new(&name)
            .file_name()
            .and_then(|leaf| leaf.to_str())
            .ok_or_else(|| io::Error::other("missing WriteFile module name"))?;
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: this handle is a new snapshot owned by this observer.
        let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
        let mut entry = MODULEENTRY32W {
            dwSize: size_of::<MODULEENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = unsafe { Module32FirstW(snapshot.as_raw_handle(), &mut entry) };
        while found != 0 {
            let end = entry
                .szModule
                .iter()
                .position(|&word| word == 0)
                .unwrap_or(entry.szModule.len());
            if String::from_utf16_lossy(&entry.szModule[..end]).eq_ignore_ascii_case(leaf) {
                return Ok((entry.modBaseAddr as usize + (local - module as usize)) as u64);
            }
            found = unsafe { Module32NextW(snapshot.as_raw_handle(), &mut entry) };
        }
        Err(io::Error::other(
            "debugged hgs did not load the WriteFile module",
        ))
    }

    // Windows requires a 16-byte aligned x64 CONTEXT at the API boundary.
    #[repr(align(16))]
    struct AlignedContext(CONTEXT);

    fn thread_context(thread: HANDLE) -> io::Result<AlignedContext> {
        let mut context = AlignedContext(CONTEXT {
            ContextFlags: CONTEXT_CONTROL_AMD64
                | CONTEXT_INTEGER_AMD64
                | CONTEXT_DEBUG_REGISTERS_AMD64,
            ..Default::default()
        });
        // The debug event holds the thread stopped.
        if unsafe { GetThreadContext(thread, &mut context.0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(context)
    }

    fn set_context(thread: HANDLE, context: &AlignedContext) -> io::Result<()> {
        if unsafe { SetThreadContext(thread, &context.0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn arm(thread: HANDLE, address: u64) -> io::Result<()> {
        let mut context = thread_context(thread)?;
        context.0.Dr0 = address;
        // Enable the local execution breakpoint in DR0.
        context.0.Dr7 = 1;
        set_context(thread, &context)
    }

    fn observe(pid: u32, process: HANDLE, snapshot: &EnterSnapshot) -> io::Result<Vec<Value>> {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut threads = HashMap::new();
        let mut address = None;
        let mut writes = Vec::new();
        let mut saw_enter = false;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::other("debugged hgs send timed out"));
            }
            let mut event = DEBUG_EVENT::default();
            if unsafe { WaitForDebugEvent(&mut event, left.as_millis().max(1) as u32) } == 0 {
                return Err(io::Error::last_os_error());
            }
            if event.dwProcessId != pid {
                return Err(io::Error::other("unexpected debuggee"));
            }
            let tid = event.dwThreadId;
            let mut status = DBG_CONTINUE;
            // SAFETY: the event code selects the active union member. Debug
            // event thread handles live until the corresponding exit event.
            unsafe {
                match event.dwDebugEventCode {
                    CREATE_PROCESS_DEBUG_EVENT => {
                        let created = event.u.CreateProcessInfo;
                        close_image(created.hFile);
                        threads.insert(tid, created.hThread);
                    }
                    CREATE_THREAD_DEBUG_EVENT => {
                        let thread = event.u.CreateThread.hThread;
                        if let Some(address) = address {
                            arm(thread, address)?;
                        }
                        threads.insert(tid, thread);
                    }
                    EXIT_THREAD_DEBUG_EVENT => {
                        threads.remove(&tid);
                    }
                    LOAD_DLL_DEBUG_EVENT => close_image(event.u.LoadDll.hFile),
                    EXCEPTION_DEBUG_EVENT => {
                        let fault = event.u.Exception.ExceptionRecord;
                        if address.is_none() && fault.ExceptionCode == EXCEPTION_BREAKPOINT {
                            let write_file = write_file_address(pid)?;
                            for &thread in threads.values() {
                                arm(thread, write_file)?;
                            }
                            address = Some(write_file);
                        } else if fault.ExceptionCode == EXCEPTION_SINGLE_STEP
                            && address == Some(fault.ExceptionAddress as u64)
                        {
                            let thread = threads[&tid];
                            let mut context = thread_context(thread)?;
                            if let Some(frame) = input_frame(process, context.0.Rdx, context.0.R8)?
                            {
                                if !saw_enter
                                    && frame["op"] == "send_keys"
                                    && frame["keys"] == json!([{"named": "Enter"}])
                                {
                                    saw_enter = true;
                                    // WriteFile has not run. Even if the
                                    // snapshot fails, retain the original
                                    // request and let it complete once.
                                    if let Err(error) = snapshot.capture(&frame, deadline) {
                                        eprintln!("windows_send_witness: {error}");
                                    }
                                }
                                writes.push(frame);
                                if writes.len() > 16 {
                                    return Err(io::Error::other(
                                        "too many input writes from the fixture",
                                    ));
                                }
                            }
                            // Resume the original instruction once instead of
                            // trapping again at the same address.
                            context.0.Dr6 = 0;
                            context.0.EFlags |= 1 << 16;
                            set_context(thread, &context)?;
                        } else {
                            status = DBG_EXCEPTION_NOT_HANDLED;
                        }
                    }
                    _ => {}
                }
                if ContinueDebugEvent(pid, tid, status) == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if event.dwDebugEventCode == EXIT_PROCESS_DEBUG_EVENT {
                return Ok(writes);
            }
        }
    }

    unsafe fn close_image(file: HANDLE) {
        if !file.is_null() {
            unsafe { CloseHandle(file) };
        }
    }

    // The x64 WriteFile arguments are buffer in RDX and byte count in R8.
    // Host requests are a little-endian length, JSON kind 0, then the object.
    fn input_frame(process: HANDLE, address: u64, length: u64) -> io::Result<Option<Value>> {
        let length = length as u32 as usize;
        if !(6..=4096).contains(&length) {
            return Ok(None);
        }
        let mut bytes = vec![0u8; length];
        let mut read = 0;
        if unsafe {
            ReadProcessMemory(
                process,
                address as _,
                bytes.as_mut_ptr().cast(),
                length,
                &mut read,
            )
        } == 0
            || read != length
        {
            return Err(io::Error::last_os_error());
        }
        if u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize != length - 4
            || bytes[4] != 0
        {
            return Ok(None);
        }
        let Ok(frame) = serde_json::from_slice::<Value>(&bytes[5..]) else {
            return Ok(None);
        };
        Ok(matches!(frame["op"].as_str(), Some("paste" | "send_keys")).then_some(frame))
    }
}
