use anyhow::{Context, Result, bail};
use std::{
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

// A timeout also applies to discovery, so a stalled OS helper cannot wedge the UI.
pub(crate) fn output(mut command: Command) -> Result<Vec<u8>> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW: hide helper consoles.
    }
    let mut child = command.spawn().context(crate::tr!(
        "desktop.could_not_start_the_system_app_management_tool"
    ))?;
    // Drain stdout concurrently so a full pipe cannot deadlock discovery.
    let mut pipe = child
        .stdout
        .take()
        .context(crate::tr!("desktop.could_not_read_the_system_tool_output"))?;
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut pipe, &mut bytes).map(|_| bytes)
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .context(crate::tr!("desktop.could_not_read_the_system_tool_status"))?
        {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!(crate::tr!(
                "desktop.the_system_app_management_tool_timed_out_try_again"
            ));
        }
        thread::sleep(Duration::from_millis(40));
    };
    let bytes = reader.join().map_err(|_| {
        anyhow::anyhow!(crate::tr!("desktop.could_not_read_the_system_tool_output"))
    })??;
    anyhow::ensure!(
        status.success(),
        crate::tr!("desktop.the_system_app_operation_failed_check_the_installation_path"; status = status)
    );
    Ok(bytes)
}
