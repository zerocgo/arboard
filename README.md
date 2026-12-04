### arboard

[![CI](https://github.com/zerocgo/arboard/actions/workflows/ci.yml/badge.svg)](https://github.com/zerocgo/arboard/actions/workflows/ci.yml)
[![Go Reference](https://pkg.go.dev/badge/github.com/zerocgo/arboard.svg)](https://pkg.go.dev/github.com/zerocgo/arboard)

Zero-`cgo` Go bindings for [`arboard`](https://github.com/1Password/arboard) powered by [`scarf`](https://github.com/ekesti/scarf).

Reads and writes UTF-8 text, HTML, and straight RGBA images (`*image.NRGBA`) on the system clipboard with `CGO_ENABLED=0` across 64-bit `linux` (pure-Rust X11 + Wayland `wlr-data-control`), `darwin` (`NSPasteboard`), and `windows` (Win32) (`amd64` and `arm64`).

#### Usage

```sh
go get github.com/zerocgo/arboard
```

```go
cb, err := arboard.NewClipboard()
if err != nil {
	log.Fatal(err)
}
defer cb.Close()

if err := cb.SetText("hello from Go"); err != nil {
	log.Fatal(err)
}

text, err := cb.GetText()
if err != nil {
	log.Fatal(err)
}
fmt.Println(text)

// HTML with optional plain-text fallback:
alt := "hello"
_ = cb.SetHtml("<b>hello</b>", &alt)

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
```

### License

[MIT](LICENSE). Made by [Ray](https://github.com/so1ve) & [Ekesti Labs](https://github.com/ekesti) with ♥️
