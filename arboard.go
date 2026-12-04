package arboard

import (
	stdimage "image"
	"math"
)

// SetNRGBA copies img onto the system clipboard as straight (non-premultiplied) RGBA8 data.
func (o *Clipboard) SetNRGBA(img *stdimage.NRGBA) error {
	if img == nil {
		return ClipboardErrorInvalidImage{}
	}
	bounds := img.Bounds()
	w, h := bounds.Dx(), bounds.Dy()
	if w <= 0 || h <= 0 {
		return ClipboardErrorInvalidImage{
			GotBytes: uint(len(img.Pix)),
		}
	}
	rowBytes := w * 4
	if img.Stride < rowBytes {
		return ClipboardErrorInvalidImage{
			Width:    uint(w),
			Height:   uint(h),
			GotBytes: uint(len(img.Pix)),
		}
	}
	expected := rowBytes * h
	if img.Stride == rowBytes {
		if len(img.Pix) < expected {
			return ClipboardErrorInvalidImage{
				Width:    uint(w),
				Height:   uint(h),
				GotBytes: uint(len(img.Pix)),
			}
		}
		return o.SetImage(uint(w), uint(h), img.Pix[:expected])
	}
	lastOff := img.PixOffset(bounds.Min.X, bounds.Min.Y+h-1)
	if lastOff < 0 || lastOff+rowBytes > len(img.Pix) {
		return ClipboardErrorInvalidImage{
			Width:    uint(w),
			Height:   uint(h),
			GotBytes: uint(len(img.Pix)),
		}
	}
	packed := make([]byte, expected)
	for y := range h {
		srcOff := img.PixOffset(bounds.Min.X, bounds.Min.Y+y)
		copy(packed[y*rowBytes:(y+1)*rowBytes], img.Pix[srcOff:srcOff+rowBytes])
	}
	return o.SetImage(uint(w), uint(h), packed)
}

// GetNRGBA reads an RGBA image from the system clipboard as a standard *image.NRGBA.
func (o *Clipboard) GetNRGBA() (*stdimage.NRGBA, error) {
	data, err := o.GetImage()
	if err != nil {
		return nil, err
	}
	if data.Width == 0 || data.Height == 0 ||
		data.Width > math.MaxInt/4 || data.Height > math.MaxInt {
		return nil, ClipboardErrorInvalidImage{
			Width:    data.Width,
			Height:   data.Height,
			GotBytes: uint(len(data.Rgba)),
		}
	}
	w := int(data.Width)
	h := int(data.Height)
	stride := w * 4
	if h > math.MaxInt/stride || len(data.Rgba) != stride*h {
		return nil, ClipboardErrorInvalidImage{
			Width:    data.Width,
			Height:   data.Height,
			GotBytes: uint(len(data.Rgba)),
		}
	}
	return &stdimage.NRGBA{
		Pix:    data.Rgba,
		Stride: stride,
		Rect:   stdimage.Rect(0, 0, w, h),
	}, nil
}
