//! Codex-specific loopback listener matching built on `crate::platform::process_port`.
use anyhow::Result;
use std::path::Path;

pub(super) fn listener_ports(expected: Option<&Path>) -> Result<Vec<u16>> {
    crate::platform::process_port::loopback_listener_ports(expected, looks_like_codex)
}

pub(super) fn verify_listener(port: u16, expected: Option<&Path>) -> Result<()> {
    crate::platform::process_port::verify_loopback_listener(port, expected, looks_like_codex)
}

fn looks_like_codex(path: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("ChatGPT.exe"))
            && (path
                .parent()
                .is_some_and(|dir| dir.join("resources/app.asar").is_file())
                || path.components().any(|part| {
                    part.as_os_str()
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .starts_with("openai.codex_")
                }))
    }
    #[cfg(target_os = "macos")]
    {
        let text = path.to_string_lossy();
        text.contains("/ChatGPT.app/Contents/") || text.contains("/Codex.app/Contents/")
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = path;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn native_listener_table_rejects_this_tools_port_as_codex() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(
            verify_listener(port, None)
                .unwrap_err()
                .to_string()
                .contains(&crate::tr!(
                    "identity.theme_debugging_port_does_not_belong_to_a_recognized";
                    port = port
                ))
        );
        verify_listener(port, Some(&std::env::current_exe().unwrap())).unwrap();
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn identity_fallback_does_not_accept_an_executable_name_alone() {
        assert!(!looks_like_codex(Path::new(r"C:\random\ChatGPT.exe")));
        assert!(!looks_like_codex(Path::new(
            r"C:\Program Files\WindowsApps\OpenAI.Codex_1\app\other.exe"
        )));
        assert!(looks_like_codex(Path::new(
            r"C:\Program Files\WindowsApps\OpenAI.Codex_1\app\ChatGPT.exe"
        )));
    }
}
