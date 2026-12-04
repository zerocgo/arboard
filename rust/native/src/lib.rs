use std::borrow::Cow;
use std::sync::{Mutex, mpsc};
use std::thread;

use ::arboard::{Clipboard as NativeClipboard, Error as NativeError, ImageData as NativeImageData};

use crate::arboard::{ClipboardError, ImageData};

enum ClipboardCmd {
    GetText(mpsc::Sender<Result<String, ClipboardError>>),
    SetText {
        text: String,
        reply: mpsc::Sender<Result<(), ClipboardError>>,
    },
    SetHtml {
        html: String,
        alt_text: Option<String>,
        reply: mpsc::Sender<Result<(), ClipboardError>>,
    },
    GetImage(mpsc::Sender<Result<ImageData, ClipboardError>>),
    SetImage {
        width: usize,
        height: usize,
        rgba: Vec<u8>,
        reply: mpsc::Sender<Result<(), ClipboardError>>,
    },
    Clear(mpsc::Sender<Result<(), ClipboardError>>),
    Shutdown,
}

fn map_error(err: NativeError) -> ClipboardError {
    match err {
        NativeError::ContentNotAvailable => ClipboardError::ContentNotAvailable,
        NativeError::ClipboardNotSupported => ClipboardError::ClipboardNotSupported,
        NativeError::ClipboardOccupied => ClipboardError::ClipboardOccupied,
        NativeError::ConversionFailure => ClipboardError::ConversionFailure,
        NativeError::Unknown { description } => ClipboardError::Unknown(description),
        other => ClipboardError::Unknown(other.to_string()),
    }
}

#[scarf::bridge]
#[allow(clippy::needless_pass_by_value)]
pub mod arboard {
    use super::{
        ClipboardCmd, Cow, Mutex, NativeClipboard, NativeImageData, map_error, mpsc, thread,
    };

    #[scarf(pod)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ImageSize {
        pub width: usize,
        pub height: usize,
    }

    #[scarf(record)]
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ImageData {
        pub width: usize,
        pub height: usize,
        pub rgba: Vec<u8>,
    }

    #[scarf(export)]
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ClipboardError {
        ContentNotAvailable,
        ClipboardNotSupported,
        ClipboardOccupied,
        ConversionFailure,
        InvalidImage {
            width: usize,
            height: usize,
            got_bytes: usize,
        },
        Unknown(String),
    }

    #[scarf(export)]
    pub fn validate_image_buffer(
        width: usize,
        height: usize,
        byte_len: usize,
    ) -> Result<(), ClipboardError> {
        let expected = width
            .checked_mul(height)
            .and_then(|pixels| pixels.checked_mul(4));
        if width == 0 || height == 0 || expected != Some(byte_len) {
            return Err(ClipboardError::InvalidImage {
                width,
                height,
                got_bytes: byte_len,
            });
        }
        Ok(())
    }

    #[scarf(object)]
    pub struct Clipboard {
        tx: Mutex<Option<mpsc::Sender<ClipboardCmd>>>,
        thread: Mutex<Option<thread::JoinHandle<()>>>,
    }

    impl Drop for Clipboard {
        fn drop(&mut self) {
            if let Some(tx) = self.tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = tx.send(ClipboardCmd::Shutdown);
            }
            if let Some(handle) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = handle.join();
            }
        }
    }

    impl Clipboard {
        fn send_cmd<T>(
            &self,
            build: impl FnOnce(mpsc::Sender<Result<T, ClipboardError>>) -> ClipboardCmd,
        ) -> Result<T, ClipboardError> {
            let guard = self.tx.lock().unwrap_or_else(|e| e.into_inner());
            let Some(tx) = guard.as_ref() else {
                return Err(ClipboardError::Unknown(
                    "clipboard worker is closed".to_string(),
                ));
            };
            let (reply_tx, reply_rx) = mpsc::channel();
            tx.send(build(reply_tx)).map_err(|_| {
                ClipboardError::Unknown("clipboard worker terminated unexpectedly".to_string())
            })?;
            reply_rx.recv().map_err(|_| {
                ClipboardError::Unknown("clipboard worker dropped reply channel".to_string())
            })?
        }

        #[scarf(export)]
        pub fn new() -> Result<Self, ClipboardError> {
            let (init_tx, init_rx) = mpsc::channel::<Result<(), ClipboardError>>();
            let (cmd_tx, cmd_rx) = mpsc::channel::<ClipboardCmd>();

            let handle = thread::Builder::new()
                .name("zerocgo-arboard".to_string())
                .spawn(move || {
                    let mut clipboard = match NativeClipboard::new() {
                        Ok(cb) => {
                            let _ = init_tx.send(Ok(()));
                            cb
                        }
                        Err(err) => {
                            let _ = init_tx.send(Err(map_error(err)));
                            return;
                        }
                    };

                    while let Ok(cmd) = cmd_rx.recv() {
                        match cmd {
                            ClipboardCmd::GetText(reply) => {
                                let _ = reply.send(clipboard.get_text().map_err(map_error));
                            }
                            ClipboardCmd::SetText { text, reply } => {
                                let _ = reply.send(clipboard.set_text(text).map_err(map_error));
                            }
                            ClipboardCmd::SetHtml {
                                html,
                                alt_text,
                                reply,
                            } => {
                                let _ = reply
                                    .send(clipboard.set_html(html, alt_text).map_err(map_error));
                            }
                            ClipboardCmd::GetImage(reply) => {
                                let res = clipboard
                                    .get_image()
                                    .map(|img| ImageData {
                                        width: img.width,
                                        height: img.height,
                                        rgba: img.bytes.into_owned(),
                                    })
                                    .map_err(map_error);
                                let _ = reply.send(res);
                            }
                            ClipboardCmd::SetImage {
                                width,
                                height,
                                rgba,
                                reply,
                            } => {
                                let img = NativeImageData {
                                    width,
                                    height,
                                    bytes: Cow::Owned(rgba),
                                };
                                let _ = reply.send(clipboard.set_image(img).map_err(map_error));
                            }
                            ClipboardCmd::Clear(reply) => {
                                let _ = reply.send(clipboard.clear().map_err(map_error));
                            }
                            ClipboardCmd::Shutdown => break,
                        }
                    }
                })
                .map_err(|err| ClipboardError::Unknown(err.to_string()))?;

            match init_rx.recv() {
                Ok(Ok(())) => Ok(Self {
                    tx: Mutex::new(Some(cmd_tx)),
                    thread: Mutex::new(Some(handle)),
                }),
                Ok(Err(err)) => {
                    let _ = handle.join();
                    Err(err)
                }
                Err(_) => {
                    let _ = handle.join();
                    Err(ClipboardError::Unknown(
                        "clipboard worker exited before initialization".to_string(),
                    ))
                }
            }
        }

        #[scarf(export)]
        pub fn get_text(&self) -> Result<String, ClipboardError> {
            self.send_cmd(ClipboardCmd::GetText)
        }

        #[scarf(export)]
        pub fn set_text(&self, text: &str) -> Result<(), ClipboardError> {
            let owned = text.to_string();
            self.send_cmd(|reply| ClipboardCmd::SetText { text: owned, reply })
        }

        #[scarf(export)]
        pub fn set_html(&self, html: &str, alt_text: Option<String>) -> Result<(), ClipboardError> {
            let owned = html.to_string();
            self.send_cmd(|reply| ClipboardCmd::SetHtml {
                html: owned,
                alt_text,
                reply,
            })
        }

        #[scarf(export)]
        pub fn get_image(&self) -> Result<ImageData, ClipboardError> {
            self.send_cmd(ClipboardCmd::GetImage)
        }

        #[scarf(export)]
        pub fn set_image(
            &self,
            width: usize,
            height: usize,
            rgba: &[u8],
        ) -> Result<(), ClipboardError> {
            validate_image_buffer(width, height, rgba.len())?;
            let owned = rgba.to_vec();
            self.send_cmd(|reply| ClipboardCmd::SetImage {
                width,
                height,
                rgba: owned,
                reply,
            })
        }

        #[scarf(export)]
        pub fn clear(&self) -> Result<(), ClipboardError> {
            self.send_cmd(ClipboardCmd::Clear)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::arboard::{ClipboardError, ImageSize, validate_image_buffer};

    #[test]
    fn validates_image_buffer_dimensions() {
        let size = ImageSize {
            width: 16,
            height: 8,
        };
        assert_eq!(
            validate_image_buffer(size.width, size.height, 16 * 8 * 4),
            Ok(())
        );
        assert_eq!(
            validate_image_buffer(4, 4, 15),
            Err(ClipboardError::InvalidImage {
                width: 4,
                height: 4,
                got_bytes: 15,
            })
        );
        assert_eq!(
            validate_image_buffer(0, 4, 0),
            Err(ClipboardError::InvalidImage {
                width: 0,
                height: 4,
                got_bytes: 0,
            })
        );
        assert_eq!(
            validate_image_buffer(usize::MAX, 2, 0),
            Err(ClipboardError::InvalidImage {
                width: usize::MAX,
                height: 2,
                got_bytes: 0,
            })
        );
    }
}
