use anyhow::{Context, Result};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

#[test]
fn forwards_claude_arguments_after_separator() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let bwrap = root.join("bwrap");
    fs::write(&bwrap, "#!/usr/bin/env bash\nprintf '%s\\0' \"$@\"\n")?;
    fs::set_permissions(&bwrap, fs::Permissions::from_mode(0o755))?;

    for dangerous in [false, true] {
        for forwarded in [
            vec![],
            vec!["--resume"],
            vec!["--resume", "session id", "--model", "sonnet", "", "--debug"],
        ] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_claude-jail"));
            command
                .current_dir(root)
                .env("HOME", root)
                .env("CLAUDE_JAIL_BIN_DIR", root)
                .env("CLAUDE_JAIL_BWRAP", &bwrap)
                .args(["--no-github-auth", "--all-worktrees", "--rw"])
                .arg(root);
            if dangerous {
                command.arg("--dangerous");
            }
            let output = command.arg("--").args(&forwarded).output()?;
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let arguments: Vec<&[u8]> = output.stdout.split(|byte| *byte == 0).collect();
            let separator = arguments
                .iter()
                .position(|argument| *argument == b"--")
                .context("missing bwrap command separator")?;
            let mut expected: Vec<&[u8]> = vec![b"claude"];
            if dangerous {
                expected.push(b"--dangerously-skip-permissions");
            }
            expected.extend(forwarded.iter().map(|argument| argument.as_bytes()));
            expected.push(b"");
            assert_eq!(&arguments[separator + 1..], expected.as_slice());
        }
    }
    Ok(())
}
