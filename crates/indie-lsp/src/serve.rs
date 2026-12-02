//! Serves an [`LspBridge`] over a pair of byte streams (stdio for `indie lsp`).

use std::io::{self, BufReader, Read, Write};
use std::sync::Arc;
use std::thread;

use crate::bridge::LspBridge;
use crate::framing::{self, FrameError};

/// Forwards framed messages from `input` to the server and the server's messages to
/// `output`, until the server is gone or the client hangs up.
///
/// The input is read on a detached thread: a client that has already left can't be
/// waited for, and stdin can't be interrupted. If the client closes the stream without
/// sending `exit`, the server is shut down.
pub fn serve(
    bridge: Arc<LspBridge>,
    input: impl Read + Send + 'static,
    mut output: impl Write,
) -> io::Result<()> {
    let reader_bridge = bridge.clone();
    thread::spawn(move || {
        let mut input = BufReader::new(input);
        loop {
            match framing::read_message(&mut input) {
                Ok(Some(msg)) => {
                    if reader_bridge.send(msg).is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(FrameError::Json(_)) => continue,
                Err(_) => break,
            }
        }
        reader_bridge.shutdown();
    });
    while let Some(msg) = bridge.recv() {
        framing::write_message(&mut output, &msg)?;
    }
    Ok(())
}
