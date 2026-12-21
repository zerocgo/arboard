## arboard

[![CI](https://github.com/zerocgo/arboard/actions/workflows/ci.yml/badge.svg)](https://github.com/zerocgo/arboard/actions/workflows/ci.yml)
[![Go Reference](https://pkg.go.dev/badge/github.com/zerocgo/arboard.svg)](https://pkg.go.dev/github.com/zerocgo/arboard)

Zero-`cgo` Go bindings for [`arboard`](https://github.com/1Password/arboard) powered by [`scarf`](https://github.com/ekesti/scarf).

Reads and writes UTF-8 text, HTML, file path lists, and straight RGBA8 images (`*image.NRGBA` and zero-copy buffer reads via `GetImageInto`) on the system clipboard with `CGO_ENABLED=0` across 64-bit `linux` (pure-Rust X11 + Wayland `wlr-data-control`), `darwin` (`NSPasteboard`), and `windows` (Win32) (`amd64` and `arm64`).

### Usage

```sh
go get github.com/zerocgo/arboard
```

```go
cb, err := arboard.NewClipboard()
if err != nil {
	log.Fatal(err)
}
defer cb.Close()

// UTF-8 text:
if err := cb.SetText("hello from Go"); err != nil {
	log.Fatal(err)
}
text, err := cb.GetText()
if err != nil {
	log.Fatal(err)
}
fmt.Println(text)

// HTML (with optional plain-text fallback on write):
alt := "hello"
_ = cb.SetHtml("<b>hello</b>", &alt)
html, _ := cb.GetHtml()
_ = html

// File path lists:
_ = cb.SetFileList([]string{"/path/to/file.txt"})
files, _ := cb.GetFileList()
_ = files

// Standard Go *image.NRGBA round-trip:
img := image.NewNRGBA(image.Rect(0, 0, 32, 32))
if err := cb.SetNRGBA(img); err != nil {
	log.Fatal(err)
}
got, err := cb.GetNRGBA()
if err != nil {
	log.Fatal(err)
}
_ = got

// Zero-copy RGBA8 image read into a reusable buffer:
buf := make([]byte, 32*32*4)
size, err := cb.GetImageInto(buf)
// Returns arboard.ClipboardErrorBufferTooSmall{Need, Got} if buf is too small.
_, _ = size, err
```

### Platform Notes

- **Linux (X11 & Wayland):** Clipboard data is owned and served by the process that wrote it. Keep the `*arboard.Clipboard` handle open for as long as other applications need to paste the data (or run a desktop clipboard manager); closing the handle or exiting the process can clear the clipboard.
- **macOS & Windows:** `SetFileList` requires valid, existing file paths and returns `ClipboardErrorConversionFailure` if the list is empty or contains empty paths.

### License

Copyright © 2026 [Ray](https://github.com/so1ve) ([Ekesti Labs](https://github.com/ekesti))

`arboard` is licensed under the [MIT License](LICENSE).
