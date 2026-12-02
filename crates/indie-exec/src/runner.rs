//! A tiny seam for "run one program and give me its output" so code that talks to host
//! programs (`wsl.exe`, `docker`, `df`) can be tested with fakes. Argument vectors only
//! (CLAUDE.md rule 2); the real runner kills the whole process tree on timeout or cancel
//! (rule 6).

use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use crate::process::{CancelToken, Output, run_command};

pub trait Runner: Send + Sync {
    /// Runs `program args...` and returns its output, or an error when it cannot start.
    fn run(
        &self,
        program: &str,
        args: &[String],
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<Output, String>;
}

/// Runs real programs. `wsl.exe` gets `WSL_UTF8=1`; its output is decoded from UTF-16LE when
/// the variable is ignored (older WSL builds).
pub struct SystemRunner;

impl Runner for SystemRunner {
    fn run(
        &self,
        program: &str,
        args: &[String],
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<Output, String> {
        let mut cmd = Command::new(program);
        cmd.args(args);
        let is_wsl = program.eq_ignore_ascii_case("wsl.exe") || program.eq_ignore_ascii_case("wsl");
        if is_wsl {
            cmd.env("WSL_UTF8", "1");
        }
        let mut out = run_command(cmd, Some(timeout), cancel, &|_, _| {}, &|_| true)
            .map_err(|e| e.to_string())?;
        if is_wsl {
            out.stdout = decode_wsl(&out.stdout);
            out.stderr = decode_wsl(&out.stderr);
        }
        Ok(out)
    }
}

/// Older wsl.exe builds print UTF-16LE, which arrives here as ASCII with NULs.
/// shortcut: non-ASCII text in that mode is lost; modern WSL honours WSL_UTF8.
fn decode_wsl(text: &str) -> String {
    text.replace(['\0', '\u{feff}'], "")
}

/// A canned response for [`FakeRunner`].
pub struct Canned {
    pub program: &'static str,
    /// The call matches when these are a prefix of the arguments.
    pub args_prefix: Vec<&'static str>,
    pub code: i32,
    pub stdout: &'static str,
}

/// Answers from a list and records every call. An unmatched call is an error, so a test
/// notices a program the code starts that it did not expect.
#[derive(Default)]
pub struct FakeRunner {
    pub canned: Vec<Canned>,
    pub calls: Mutex<Vec<Vec<String>>>,
}

impl FakeRunner {
    pub fn new(canned: Vec<Canned>) -> Self {
        Self {
            canned,
            calls: Mutex::new(Vec::new()),
        }
    }

    /// Every call as `[program, args...]`.
    pub fn calls(&self) -> Vec<Vec<String>> {
        self.calls.lock().unwrap().clone()
    }
}

impl Runner for FakeRunner {
    fn run(
        &self,
        program: &str,
        args: &[String],
        _timeout: Duration,
        _cancel: &CancelToken,
    ) -> Result<Output, String> {
        let mut call = vec![program.to_string()];
        call.extend(args.iter().cloned());
        self.calls.lock().unwrap().push(call);
        let hit = self.canned.iter().find(|c| {
            c.program == program
                && c.args_prefix.len() <= args.len()
                && c.args_prefix.iter().zip(args).all(|(a, b)| a == b)
        });
        match hit {
            Some(c) => Ok(Output {
                exit_code: Some(c.code),
                stdout: c.stdout.to_string(),
                stderr: String::new(),
                duration_ms: 0,
                timed_out: false,
                cancelled: false,
            }),
            None => Err(format!("{program}: not found (fake)")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_matches_by_prefix_and_records() {
        let r = FakeRunner::new(vec![Canned {
            program: "wsl.exe",
            args_prefix: vec!["--status"],
            code: 0,
            stdout: "ok",
        }]);
        let c = CancelToken::new();
        let out = r
            .run("wsl.exe", &["--status".into()], Duration::from_secs(1), &c)
            .unwrap();
        assert_eq!(out.stdout, "ok");
        assert!(r.run("docker", &[], Duration::from_secs(1), &c).is_err());
        assert_eq!(r.calls().len(), 2);
    }
}
