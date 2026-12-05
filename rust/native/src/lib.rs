use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::{Mutex, mpsc};
use std::thread;

use ::arboard::{Clipboard as NativeClipboard, Error as NativeError, ImageData as NativeImageData};

use crate::arboard::{ClipboardError, ImageData, ImageSize};

enum ClipboardCmd {
    GetText(mpsc::Sender<Result<String, ClipboardError>>),
    SetText {
        text: String,
        reply: mpsc::Sender<Result<(), ClipboardError>>,
    },
    GetHtml(mpsc::Sender<Result<String, ClipboardError>>),
    SetHtml {
        html: String,
        alt_text: Option<String>,
        reply: mpsc::Sender<Result<(), ClipboardError>>,
    },
    GetFileList(mpsc::Sender<Result<Vec<String>, ClipboardError>>),
    SetFileList {
        paths: Vec<PathBuf>,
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

fn prepare_file_list(paths: Vec<String>) -> Result<Vec<PathBuf>, ClipboardError> {
    if paths.is_empty() || paths.iter().any(String::is_empty) {
        return Err(ClipboardError::ConversionFailure);
    }
    Ok(paths.into_iter().map(PathBuf::from).collect())
}

fn convert_file_list(paths: Vec<PathBuf>) -> Result<Vec<String>, ClipboardError> {
    paths
        .into_iter()
        .map(|path| {
            path.into_os_string()
                .into_string()
                .map_err(|_| ClipboardError::ConversionFailure)
        })
        .collect()
}

fn copy_image_into(img: &ImageData, dst: &mut [u8]) -> Result<ImageSize, ClipboardError> {
    let need = img.rgba.len();
    let got = dst.len();
    if got < need {
        return Err(ClipboardError::BufferTooSmall { need, got });
    }
    dst[..need].copy_from_slice(&img.rgba);
    Ok(ImageSize {
        width: img.width,
        height: img.height,
    })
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

fn map_html_error(err: NativeError) -> ClipboardError {
    match err {
        // Upstream arboard on Windows maps missing HTML clipboard data from
        // `clipboard_win::raw::get_html` to `Error::Unknown`.
        NativeError::Unknown { ref description }
            if description == "failed to read clipboard string" =>
        {
            ClipboardError::ContentNotAvailable
        }
        other => map_error(other),
    }
}

#[scarf::bridge]
#[allow(clippy::needless_pass_by_value)]
pub mod arboard {
    use super::{
        ClipboardCmd, Cow, Mutex, NativeClipboard, NativeImageData, convert_file_list,
        copy_image_into, map_error, map_html_error, mpsc, prepare_file_list, thread,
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
        BufferTooSmall {
            need: usize,
            got: usize,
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
                            ClipboardCmd::GetHtml(reply) => {
                                let _ = reply.send(clipboard.get().html().map_err(map_html_error));
                            }
                            ClipboardCmd::SetHtml {
                                html,
                                alt_text,
                                reply,
                            } => {
                                let _ = reply
                                    .send(clipboard.set_html(html, alt_text).map_err(map_error));
                            }
                            ClipboardCmd::GetFileList(reply) => {
                                let res = clipboard
                                    .get()
                                    .file_list()
                                    .map_err(map_error)
                                    .and_then(convert_file_list);
                                let _ = reply.send(res);
                            }
                            ClipboardCmd::SetFileList { paths, reply } => {
                                let _ = reply
                                    .send(clipboard.set().file_list(&paths).map_err(map_error));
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
        pub fn get_html(&self) -> Result<String, ClipboardError> {
            self.send_cmd(ClipboardCmd::GetHtml)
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
        pub fn get_file_list(&self) -> Result<Vec<String>, ClipboardError> {
            self.send_cmd(ClipboardCmd::GetFileList)
        }

        #[scarf(export)]
        pub fn set_file_list(&self, paths: Vec<String>) -> Result<(), ClipboardError> {
            let paths = prepare_file_list(paths)?;
            self.send_cmd(|reply| ClipboardCmd::SetFileList { paths, reply })
        }

        #[scarf(export)]
        pub fn get_image(&self) -> Result<ImageData, ClipboardError> {
            self.send_cmd(ClipboardCmd::GetImage)
        }

        #[scarf(export)]
        pub fn get_image_into(&self, dst: &mut [u8]) -> Result<ImageSize, ClipboardError> {
            let img = self.send_cmd(ClipboardCmd::GetImage)?;
            copy_image_into(&img, dst)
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
    use std::path::PathBuf;

    use super::arboard::{ClipboardError, ImageData, ImageSize, validate_image_buffer};
    use super::{
        NativeError, convert_file_list, copy_image_into, map_html_error, prepare_file_list,
    };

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

    #[test]
    fn prepares_and_converts_file_lists() {
        assert_eq!(
            prepare_file_list(Vec::new()),
            Err(ClipboardError::ConversionFailure)
        );
        assert_eq!(
            prepare_file_list(vec![String::new()]),
            Err(ClipboardError::ConversionFailure)
        );
        assert_eq!(
            prepare_file_list(vec!["/tmp/a.txt".to_string(), String::new()]),
            Err(ClipboardError::ConversionFailure)
        );

        let prepared =
            prepare_file_list(vec!["/tmp/a.txt".to_string(), "/tmp/b.txt".to_string()]).unwrap();
        assert_eq!(
            prepared,
            vec![PathBuf::from("/tmp/a.txt"), PathBuf::from("/tmp/b.txt")]
        );
        assert_eq!(
            convert_file_list(prepared),
            Ok(vec!["/tmp/a.txt".to_string(), "/tmp/b.txt".to_string()])
        );
    }

    #[test]
    fn copies_image_into_caller_buffer() {
        let img = ImageData {
            width: 2,
            height: 1,
            rgba: vec![1, 2, 3, 4, 5, 6, 7, 8],
        };

        let mut small = [0u8; 4];
        assert_eq!(
            copy_image_into(&img, &mut small),
            Err(ClipboardError::BufferTooSmall { need: 8, got: 4 })
        );

        let mut dst = [0u8; 10];
        let size = copy_image_into(&img, &mut dst).unwrap();
        assert_eq!(
            size,
            ImageSize {
                width: 2,
                height: 1,
            }
        );
        assert_eq!(&dst[..8], &img.rgba);
        assert_eq!(&dst[8..], &[0, 0]);
    }

    #[test]
    fn maps_windows_missing_html_error() {
        assert_eq!(
            map_html_error(NativeError::Unknown {
                description: "failed to read clipboard string".to_string(),
            }),
            ClipboardError::ContentNotAvailable
        );
        assert_eq!(
            map_html_error(NativeError::Unknown {
                description: "other error".to_string(),
            }),
            ClipboardError::Unknown("other error".to_string())
        );
    }
}
