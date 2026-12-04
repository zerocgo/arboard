package arboard

import (
	"bytes"
	"errors"
	stdimage "image"
	"image/color"
	"math"
	"os"
	"path/filepath"
	"strings"
	"testing"

	scarf "github.com/ekesti/scarf/runtime"
)

func initTestLib(t testing.TB) {
	t.Helper()
	if p := os.Getenv("SCARF_TEST_LIB"); p != "" {
		if err := Init(scarf.WithPath(p)); err != nil {
			t.Fatalf("Init(%q): %v", p, err)
		}
		return
	}
	if err := Init(); err != nil {
		if os.Getenv("SCARF_REQUIRE_EMBEDDED") != "" {
			t.Fatalf("Init() with embedded library failed: %v", err)
		}
		t.Skipf("skipping FFI test (set SCARF_TEST_LIB or embed native lib): %v", err)
	}
}

func isAcceptableReadError(err error) bool {
	var contentNotAvail ClipboardErrorContentNotAvailable
	var convFail ClipboardErrorConversionFailure
	var occupied ClipboardErrorClipboardOccupied
	var notSupported ClipboardErrorClipboardNotSupported
	return errors.As(err, &contentNotAvail) ||
		errors.As(err, &convFail) ||
		errors.As(err, &occupied) ||
		errors.As(err, &notSupported)
}

func TestValidateImageBuffer(t *testing.T) {
	initTestLib(t)

	if err := ValidateImageBuffer(16, 8, 16*8*4); err != nil {
		t.Fatalf("ValidateImageBuffer valid: %v", err)
	}

	cases := []struct {
		name    string
		width   uint
		height  uint
		byteLen uint
	}{
		{name: "short_buffer", width: 4, height: 4, byteLen: 15},
		{name: "zero_width", width: 0, height: 4, byteLen: 0},
		{name: "zero_height", width: 4, height: 0, byteLen: 0},
		{name: "overflow", width: math.MaxUint, height: 2, byteLen: 0},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			err := ValidateImageBuffer(tc.width, tc.height, tc.byteLen)
			var invalid ClipboardErrorInvalidImage
			if !errors.As(err, &invalid) {
				t.Fatalf("expected ClipboardErrorInvalidImage, got %T (%v)", err, err)
			}
			if invalid.Width != tc.width || invalid.Height != tc.height || invalid.GotBytes != tc.byteLen {
				t.Fatalf("got %+v, want {Width:%d Height:%d GotBytes:%d}", invalid, tc.width, tc.height, tc.byteLen)
			}
		})
	}
}

func TestClipboard(t *testing.T) {
	initTestLib(t)

	cb, err := NewClipboard()
	if err != nil {
		var notSupported ClipboardErrorClipboardNotSupported
		var unknown ClipboardErrorUnknown
		if errors.As(err, &notSupported) || errors.As(err, &unknown) {
			t.Skipf("clipboard unavailable in this environment: %v", err)
		}
		t.Fatalf("NewClipboard returned unexpected error %T: %v", err, err)
	}
	defer cb.Close()

	// Invalid image dimensions/buffers fail validation before touching the clipboard.
	err = cb.SetImage(4, 4, []byte{1, 2, 3})
	var invalid ClipboardErrorInvalidImage
	if !errors.As(err, &invalid) || invalid.Width != 4 || invalid.Height != 4 || invalid.GotBytes != 3 {
		t.Fatalf("SetImage invalid = %T (%v), want ClipboardErrorInvalidImage{4, 4, 3}", err, err)
	}

	err = cb.SetNRGBA(nil)
	if !errors.As(err, &invalid) {
		t.Fatalf("SetNRGBA(nil) = %T (%v), want ClipboardErrorInvalidImage", err, err)
	}

	err = cb.SetNRGBA(&stdimage.NRGBA{})
	if !errors.As(err, &invalid) {
		t.Fatalf("SetNRGBA(empty) = %T (%v), want ClipboardErrorInvalidImage", err, err)
	}

	// Empty file lists and empty path entries fail validation before touching the clipboard.
	for _, paths := range [][]string{nil, {}, {""}, {"/tmp/a.txt", ""}} {
		err = cb.SetFileList(paths)
		var convFail ClipboardErrorConversionFailure
		if !errors.As(err, &convFail) {
			t.Fatalf("SetFileList(%#v) = %T (%v), want ClipboardErrorConversionFailure", paths, err, err)
		}
	}

	// Read current clipboard formats without modifying the user's clipboard.
	if _, err := cb.GetText(); err != nil && !isAcceptableReadError(err) {
		t.Fatalf("GetText returned unexpected error %T: %v", err, err)
	}
	if _, err := cb.GetHtml(); err != nil && !isAcceptableReadError(err) {
		t.Fatalf("GetHtml returned unexpected error %T: %v", err, err)
	}
	if _, err := cb.GetFileList(); err != nil && !isAcceptableReadError(err) {
		t.Fatalf("GetFileList returned unexpected error %T: %v", err, err)
	}
	if _, err := cb.GetImageInto(make([]byte, 1)); err != nil {
		var tooSmall ClipboardErrorBufferTooSmall
		if errors.As(err, &tooSmall) {
			if tooSmall.Got != 1 || tooSmall.Need <= 1 {
				t.Fatalf("GetImageInto(1 byte) returned unexpected BufferTooSmall: %+v", tooSmall)
			}
		} else if !isAcceptableReadError(err) {
			t.Fatalf("GetImageInto returned unexpected error %T: %v", err, err)
		}
	}

	if os.Getenv("ARBOARD_TEST_WRITE") == "1" {
		const wantText = "zerocgo/arboard round-trip"
		if err := cb.SetText(wantText); err != nil {
			t.Fatalf("SetText: %v", err)
		}
		gotText, err := cb.GetText()
		if err != nil {
			t.Fatalf("GetText after SetText: %v", err)
		}
		if gotText != wantText {
			t.Fatalf("GetText = %q, want %q", gotText, wantText)
		}

		const wantHTML = "<b>hello</b>"
		alt := "hello"
		if err := cb.SetHtml(wantHTML, &alt); err != nil {
			t.Fatalf("SetHtml: %v", err)
		}
		gotHTML, err := cb.GetHtml()
		if err != nil {
			t.Fatalf("GetHtml after SetHtml: %v", err)
		}
		if !strings.Contains(gotHTML, wantHTML) {
			t.Fatalf("GetHtml = %q, want substring %q", gotHTML, wantHTML)
		}

		tmpFile := filepath.Join(t.TempDir(), "sample.txt")
		if err := os.WriteFile(tmpFile, []byte("ok"), 0o600); err != nil {
			t.Fatalf("WriteFile: %v", err)
		}
		if err := cb.SetFileList([]string{tmpFile}); err != nil {
			t.Fatalf("SetFileList: %v", err)
		}
		gotFiles, err := cb.GetFileList()
		if err != nil {
			t.Fatalf("GetFileList after SetFileList: %v", err)
		}
		if len(gotFiles) != 1 {
			t.Fatalf("GetFileList len = %d (%v), want 1", len(gotFiles), gotFiles)
		}

		img := stdimage.NewNRGBA(stdimage.Rect(0, 0, 2, 2))
		img.SetNRGBA(0, 0, color.NRGBA{R: 255, G: 0, B: 0, A: 255})
		img.SetNRGBA(1, 0, color.NRGBA{R: 0, G: 255, B: 0, A: 255})
		img.SetNRGBA(0, 1, color.NRGBA{R: 0, G: 0, B: 255, A: 255})
		img.SetNRGBA(1, 1, color.NRGBA{R: 255, G: 255, B: 255, A: 128})
		if err := cb.SetNRGBA(img); err != nil {
			t.Fatalf("SetNRGBA: %v", err)
		}
		gotImg, err := cb.GetNRGBA()
		if err != nil {
			t.Fatalf("GetNRGBA: %v", err)
		}
		if gotImg.Bounds().Dx() != 2 || gotImg.Bounds().Dy() != 2 {
			t.Fatalf("GetNRGBA bounds = %v, want 2x2", gotImg.Bounds())
		}

		_, err = cb.GetImageInto(make([]byte, 4))
		var tooSmall ClipboardErrorBufferTooSmall
		if !errors.As(err, &tooSmall) || tooSmall.Need != 16 || tooSmall.Got != 4 {
			t.Fatalf("GetImageInto(4 bytes) = %T (%v), want ClipboardErrorBufferTooSmall{Need:16 Got:4}", err, err)
		}

		dst := make([]byte, 16)
		size, err := cb.GetImageInto(dst)
		if err != nil {
			t.Fatalf("GetImageInto(16 bytes): %v", err)
		}
		if size.Width != 2 || size.Height != 2 {
			t.Fatalf("GetImageInto size = %+v, want {Width:2 Height:2}", size)
		}
		if !bytes.Equal(dst, gotImg.Pix) {
			t.Fatalf("GetImageInto pixels = %v, want %v", dst, gotImg.Pix)
		}

		if err := cb.Clear(); err != nil {
			t.Fatalf("Clear: %v", err)
		}
	}
}
