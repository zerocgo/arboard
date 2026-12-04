package arboard

import (
	"errors"
	stdimage "image"
	"image/color"
	"math"
	"os"
	"path/filepath"
	"testing"

	scarf "github.com/ekesti/scarf/runtime"
)

func testLibPath(t testing.TB) string {
	t.Helper()
	if p := os.Getenv("SCARF_TEST_LIB"); p != "" {
		return p
	}
	return filepath.Join("target", "release", scarf.PlatformLibFilename(DefaultLibName))
}

func initDefaultForTest(t testing.TB) {
	t.Helper()
	SetDefaultOptions(scarf.WithPath(testLibPath(t)))
	if err := Init(); err != nil {
		t.Fatalf("Init: %v", err)
	}
}

func TestValidateImageBuffer(t *testing.T) {
	initDefaultForTest(t)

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
	initDefaultForTest(t)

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

	// Read current clipboard text without modifying the user's clipboard.
	if _, err := cb.GetText(); err != nil {
		var contentNotAvail ClipboardErrorContentNotAvailable
		var convFail ClipboardErrorConversionFailure
		var occupied ClipboardErrorClipboardOccupied
		if !errors.As(err, &contentNotAvail) &&
			!errors.As(err, &convFail) &&
			!errors.As(err, &occupied) {
			t.Fatalf("GetText returned unexpected error %T: %v", err, err)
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

		alt := "hello"
		if err := cb.SetHtml("<b>hello</b>", &alt); err != nil {
			t.Fatalf("SetHtml: %v", err)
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

		if err := cb.Clear(); err != nil {
			t.Fatalf("Clear: %v", err)
		}
	}
}
