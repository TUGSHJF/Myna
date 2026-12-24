use std::path::Path;
use std::ptr;

use anyhow::{bail, Result};
use windows::core::{w, PCWSTR};
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::Graphics::GdiPlus::{
    ColorAdjustTypeBitmap, ColorMatrix, ColorMatrixFlagsDefault, DashCapRound, FillModeAlternate,
    FontStyleBold, FontStyleRegular, GdipAddPathArc, GdipAddPathLine, GdipAddPathRectangle,
    GdipClosePathFigure, GdipCreateBitmapFromFile, GdipCreateBitmapFromScan0, GdipCreateFont,
    GdipCreateFontFamilyFromName, GdipCreateFromHDC, GdipCreateImageAttributes,
    GdipCreateLineBrush, GdipCreatePath, GdipCreatePen1, GdipCreateSolidFill,
    GdipCreateStringFormat, GdipDeleteBrush, GdipDeleteFont, GdipDeleteFontFamily,
    GdipDeleteGraphics, GdipDeletePath, GdipDeletePen, GdipDeleteStringFormat, GdipDisposeImage,
    GdipDisposeImageAttributes, GdipDrawEllipse, GdipDrawImageRect, GdipDrawImageRectRect,
    GdipDrawLine, GdipDrawPath, GdipDrawString, GdipFillPath, GdipGetImageGraphicsContext,
    GdipGetImageHeight, GdipGetImageWidth, GdipMeasureString, GdipSetImageAttributesColorMatrix,
    GdipSetLinePresetBlend, GdipSetPenLineCap197819, GdipSetPenLineJoin, GdipSetSmoothingMode,
    GdipSetStringFormatAlign, GdipSetStringFormatFlags, GdipSetStringFormatLineAlign,
    GdipSetStringFormatTrimming, GdipSetTextRenderingHint, GdiplusShutdown, GdiplusStartup,
    GdiplusStartupInput, GpBitmap, GpBrush, GpFont, GpFontFamily, GpGraphics, GpImage,
    GpImageAttributes, GpLineGradient, GpPath, GpPen, GpSolidFill, GpStringFormat, LineCapRound,
    LineJoinRound, Ok as GdipOk, PixelFormatAlpha, PixelFormatGDI, PixelFormatPAlpha, PointF,
    RectF, SmoothingModeAntiAlias, StringAlignmentCenter, StringAlignmentNear,
    StringFormatFlagsMeasureTrailingSpaces, StringFormatFlagsNoWrap,
    StringTrimmingEllipsisCharacter, TextRenderingHintAntiAliasGridFit, UnitPixel,
    WrapModeTileFlipXY,
};

use crate::util::to_wide;

const PIXEL_FORMAT_32BPP_PARGB: i32 =
    (11 | (32 << 8) | PixelFormatGDI | PixelFormatAlpha | PixelFormatPAlpha) as i32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Back,
    Forward,
    Reload,
    Home,
    Stop,
    Lock,
    Shield,
    Menu,
    Gear,
    Info,
    Power,
    Plus,
    Close,
    Minimize,
    Maximize,
    Restore,
    ChevronDown,
    Puzzle,
    Check,
    Pin,
    Globe,
    Search,
    Activity,
    Moon,
    Clock,
    Tab,
    Star,
}

/// Process-lifetime guard for GDI+ startup and shutdown.
pub struct GdiPlusGuard {
    token: usize,
}

impl GdiPlusGuard {
    pub fn startup() -> Result<Self> {
        let mut token = 0usize;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        let status = unsafe { GdiplusStartup(&mut token, &input, ptr::null_mut()) };
        if status != GdipOk {
            bail!("GdiplusStartup failed with status {:?}", status);
        }
        Ok(Self { token })
    }
}

impl Drop for GdiPlusGuard {
    fn drop(&mut self) {
        if self.token != 0 {
            unsafe { GdiplusShutdown(self.token) };
        }
    }
}

#[allow(dead_code)]
pub fn rounded_rect_fill(hdc: HDC, rect: [f32; 4], radius: f32, gradient_stops: &[u32]) {
    if let Some(canvas) = GraphicsCanvas::from_hdc(hdc) {
        canvas.rounded_rect_fill(rect, radius, gradient_stops);
    }
}

#[allow(dead_code)]
pub fn rounded_rect_stroke(hdc: HDC, rect: [f32; 4], radius: f32, color: u32, width: f32) {
    if let Some(canvas) = GraphicsCanvas::from_hdc(hdc) {
        canvas.rounded_rect_stroke(rect, radius, color, width);
    }
}

#[allow(dead_code)]
pub fn glass_pill(hdc: HDC, rect: [f32; 4], bg_color: u32, border_color: u32, border_width: f32) {
    if let Some(canvas) = GraphicsCanvas::from_hdc(hdc) {
        canvas.glass_pill(rect, bg_color, border_color, border_width);
    }
}

#[allow(dead_code)]
pub fn draw_glyph(hdc: HDC, glyph: Glyph, x: f32, y: f32, size: f32, color: u32) {
    if let Some(canvas) = GraphicsCanvas::from_hdc(hdc) {
        canvas.draw_glyph(glyph, x, y, size, color);
    }
}

pub struct CachedBitmap {
    bitmap: *mut GpBitmap,
    width: u32,
    height: u32,
}

impl CachedBitmap {
    /// Loads a PNG/image file natively via GDI+ (`GdipCreateBitmapFromFile`).
    pub fn from_file(path: &Path) -> Option<Self> {
        let wide = to_wide(&path.to_string_lossy());
        let mut bitmap: *mut GpBitmap = ptr::null_mut();
        if unsafe { GdipCreateBitmapFromFile(PCWSTR(wide.as_ptr()), &mut bitmap) } != GdipOk
            || bitmap.is_null()
        {
            return None;
        }
        let mut width = 0u32;
        let mut height = 0u32;
        unsafe {
            GdipGetImageWidth(bitmap as *mut GpImage, &mut width);
            GdipGetImageHeight(bitmap as *mut GpImage, &mut height);
        }
        if width == 0 || height == 0 {
            unsafe { GdipDisposeImage(bitmap as *mut GpImage) };
            return None;
        }
        Some(Self {
            bitmap,
            width,
            height,
        })
    }
}

impl Drop for CachedBitmap {
    fn drop(&mut self) {
        if !self.bitmap.is_null() {
            unsafe { GdipDisposeImage(self.bitmap as *mut GpImage) };
            self.bitmap = ptr::null_mut();
        }
    }
}

pub struct GraphicsCanvas {
    gfx: *mut GpGraphics,
    bitmap: *mut GpBitmap,
}

impl GraphicsCanvas {
    pub fn from_hdc(hdc: HDC) -> Option<Self> {
        create_graphics(hdc).map(|gfx| Self {
            gfx,
            bitmap: ptr::null_mut(),
        })
    }

    /// Creates a premultiplied ARGB canvas backed by a 32bpp DIB scanline buffer.
    ///
    /// # Safety
    /// `scan0` must point to at least `(width * height * 4)` writable bytes for the
    /// lifetime of this `GraphicsCanvas`.
    pub unsafe fn from_pargb_bits(width: i32, height: i32, scan0: *mut u8) -> Option<Self> {
        if width <= 0 || height <= 0 || scan0.is_null() {
            return None;
        }
        let mut bitmap: *mut GpBitmap = ptr::null_mut();
        let stride = width * 4;
        if unsafe {
            GdipCreateBitmapFromScan0(
                width,
                height,
                stride,
                PIXEL_FORMAT_32BPP_PARGB,
                Some(scan0 as *const u8),
                &mut bitmap,
            )
        } != GdipOk
            || bitmap.is_null()
        {
            return None;
        }

        let mut gfx: *mut GpGraphics = ptr::null_mut();
        if unsafe { GdipGetImageGraphicsContext(bitmap as *mut GpImage, &mut gfx) } != GdipOk
            || gfx.is_null()
        {
            unsafe { GdipDisposeImage(bitmap as *mut GpImage) };
            return None;
        }

        unsafe {
            GdipSetSmoothingMode(gfx, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(gfx, TextRenderingHintAntiAliasGridFit);
        }
        Some(Self { gfx, bitmap })
    }

    pub fn fill_rect_gradient(&self, rect: [f32; 4], stops: &[u32]) {
        rounded_rect_fill_gfx(self.gfx, rect, 0.0, stops, false);
    }

    pub fn rounded_rect_fill(&self, rect: [f32; 4], radius: f32, stops: &[u32]) {
        rounded_rect_fill_gfx(self.gfx, rect, radius, stops, false);
    }

    pub fn rounded_rect_fill_vertical(&self, rect: [f32; 4], radius: f32, stops: &[u32]) {
        rounded_rect_fill_gfx(self.gfx, rect, radius, stops, true);
    }

    pub fn rounded_rect_stroke(&self, rect: [f32; 4], radius: f32, color: u32, width: f32) {
        rounded_rect_stroke_gfx(self.gfx, rect, radius, color, width);
    }

    pub fn glass_pill(&self, rect: [f32; 4], bg_color: u32, border_color: u32, border_width: f32) {
        let radius = rect[3] * 0.5;
        rounded_rect_fill_gfx(self.gfx, rect, radius, &[bg_color], false);
        rounded_rect_stroke_gfx(self.gfx, rect, radius, border_color, border_width);
    }

    pub fn draw_glyph(&self, glyph: Glyph, x: f32, y: f32, size: f32, color: u32) {
        draw_glyph_gfx(self.gfx, glyph, x, y, size, color);
    }

    pub fn draw_pin_filled(&self, x: f32, y: f32, size: f32, stops: &[u32]) {
        draw_filled_pin_gfx(self.gfx, x, y, size, stops);
    }

    pub fn draw_bitmap(&self, bmp: &CachedBitmap, [x, y, w, h]: [f32; 4], opacity: f32) {
        if w <= 0.0 || h <= 0.0 || opacity <= 0.0 || bmp.bitmap.is_null() {
            return;
        }
        unsafe {
            if opacity >= 0.99 {
                let _ = GdipDrawImageRect(self.gfx, bmp.bitmap as *mut GpImage, x, y, w, h);
            } else {
                let mut attrs: *mut GpImageAttributes = ptr::null_mut();
                if GdipCreateImageAttributes(&mut attrs) == GdipOk && !attrs.is_null() {
                    let mut cm = ColorMatrix::default();
                    cm.m[0] = 1.0;
                    cm.m[6] = 1.0;
                    cm.m[12] = 1.0;
                    cm.m[18] = opacity.clamp(0.0, 1.0);
                    cm.m[24] = 1.0;
                    if GdipSetImageAttributesColorMatrix(
                        attrs,
                        ColorAdjustTypeBitmap,
                        true,
                        &cm,
                        ptr::null(),
                        ColorMatrixFlagsDefault,
                    ) == GdipOk
                    {
                        let _ = GdipDrawImageRectRect(
                            self.gfx,
                            bmp.bitmap as *mut GpImage,
                            x,
                            y,
                            w,
                            h,
                            0.0,
                            0.0,
                            bmp.width as f32,
                            bmp.height as f32,
                            UnitPixel,
                            attrs,
                            0,
                            ptr::null_mut(),
                        );
                    }
                    GdipDisposeImageAttributes(attrs);
                }
            }
        }
    }

    pub fn draw_line(&self, x1: f32, y1: f32, x2: f32, y2: f32, color: u32, width: f32) {
        if let Some(pen) = create_round_pen(color, width) {
            unsafe { GdipDrawLine(self.gfx, pen, x1, y1, x2, y2) };
            unsafe { GdipDeletePen(pen) };
        }
    }

    pub fn draw_text(&self, text: &str, rect: [f32; 4], font_px: f32, color: u32) {
        self.draw_text_styled(text, rect, font_px, color, false, false);
    }

    pub fn draw_text_styled(
        &self,
        text: &str,
        [x, y, w, h]: [f32; 4],
        font_px: f32,
        color: u32,
        bold: bool,
        centered: bool,
    ) {
        if text.is_empty() || w <= 0.0 || h <= 0.0 || (color >> 24) == 0 {
            return;
        }
        let mut family: *mut GpFontFamily = ptr::null_mut();
        if (unsafe {
            GdipCreateFontFamilyFromName(w!("Segoe UI Variable Text"), ptr::null_mut(), &mut family)
        } != GdipOk
            || family.is_null())
            && (unsafe {
                GdipCreateFontFamilyFromName(w!("Segoe UI"), ptr::null_mut(), &mut family)
            } != GdipOk
                || family.is_null())
        {
            return;
        }

        let style = if bold {
            FontStyleBold.0
        } else {
            FontStyleRegular.0
        };
        let align = if centered {
            StringAlignmentCenter
        } else {
            StringAlignmentNear
        };

        let mut font: *mut GpFont = ptr::null_mut();
        let mut fmt: *mut GpStringFormat = ptr::null_mut();
        let mut brush: *mut GpSolidFill = ptr::null_mut();

        unsafe {
            if GdipCreateFont(family, font_px, style, UnitPixel, &mut font) == GdipOk
                && !font.is_null()
                && GdipCreateStringFormat(0, 0, &mut fmt) == GdipOk
                && !fmt.is_null()
                && GdipCreateSolidFill(color, &mut brush) == GdipOk
                && !brush.is_null()
            {
                GdipSetStringFormatAlign(fmt, align);
                GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
                let wide = to_wide(text);
                let layout = RectF {
                    X: x,
                    Y: y,
                    Width: w,
                    Height: h,
                };
                GdipDrawString(
                    self.gfx,
                    PCWSTR(wide.as_ptr()),
                    -1,
                    font,
                    &layout,
                    fmt,
                    brush as *const GpBrush,
                );
            }
            if !brush.is_null() {
                GdipDeleteBrush(brush as *mut GpBrush);
            }
            if !fmt.is_null() {
                GdipDeleteStringFormat(fmt);
            }
            if !font.is_null() {
                GdipDeleteFont(font);
            }
            GdipDeleteFontFamily(family);
        }
    }

    /// Draws single-line ellipsized text with case-insensitive `highlight` segments rendered bold.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_highlighted(
        &self,
        text: &str,
        [x, y, w, h]: [f32; 4],
        font_px: f32,
        normal_color: u32,
        highlight_color: u32,
        base_bold: bool,
        highlight_query: &str,
    ) {
        if text.is_empty() || w <= 0.0 || h <= 0.0 || (normal_color >> 24) == 0 {
            return;
        }
        let spans = split_highlight_spans(text, highlight_query);
        if spans.len() == 1 && !spans[0].1 {
            self.draw_text_ellipsized(text, [x, y, w, h], font_px, normal_color, base_bold);
            return;
        }

        let mut family: *mut GpFontFamily = ptr::null_mut();
        if (unsafe {
            GdipCreateFontFamilyFromName(w!("Segoe UI Variable Text"), ptr::null_mut(), &mut family)
        } != GdipOk
            || family.is_null())
            && (unsafe {
                GdipCreateFontFamilyFromName(w!("Segoe UI"), ptr::null_mut(), &mut family)
            } != GdipOk
                || family.is_null())
        {
            return;
        }

        let mut font_reg: *mut GpFont = ptr::null_mut();
        let mut font_bold: *mut GpFont = ptr::null_mut();
        let mut fmt: *mut GpStringFormat = ptr::null_mut();
        let mut brush_norm: *mut GpSolidFill = ptr::null_mut();
        let mut brush_hi: *mut GpSolidFill = ptr::null_mut();

        unsafe {
            let reg_style = if base_bold {
                FontStyleBold.0
            } else {
                FontStyleRegular.0
            };
            if GdipCreateFont(family, font_px, reg_style, UnitPixel, &mut font_reg) == GdipOk
                && !font_reg.is_null()
                && GdipCreateFont(family, font_px, FontStyleBold.0, UnitPixel, &mut font_bold)
                    == GdipOk
                && !font_bold.is_null()
                && GdipCreateStringFormat(0, 0, &mut fmt) == GdipOk
                && !fmt.is_null()
                && GdipCreateSolidFill(normal_color, &mut brush_norm) == GdipOk
                && !brush_norm.is_null()
                && GdipCreateSolidFill(highlight_color, &mut brush_hi) == GdipOk
                && !brush_hi.is_null()
            {
                GdipSetStringFormatAlign(fmt, StringAlignmentNear);
                GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
                GdipSetStringFormatFlags(
                    fmt,
                    StringFormatFlagsNoWrap.0 | StringFormatFlagsMeasureTrailingSpaces.0,
                );
                GdipSetStringFormatTrimming(fmt, StringTrimmingEllipsisCharacter);

                let mut cur_x = x;
                let max_x = x + w;
                for (seg, is_match) in spans {
                    let rem = max_x - cur_x;
                    if rem <= 2.0 {
                        break;
                    }
                    let font = if is_match { font_bold } else { font_reg };
                    let brush = if is_match { brush_hi } else { brush_norm };
                    let wide = to_wide(seg);
                    let layout = RectF {
                        X: cur_x,
                        Y: y,
                        Width: rem,
                        Height: h,
                    };
                    let mut bounds = RectF::default();
                    let _ = GdipMeasureString(
                        self.gfx,
                        PCWSTR(wide.as_ptr()),
                        -1,
                        font,
                        &layout,
                        fmt,
                        &mut bounds,
                        ptr::null_mut(),
                        ptr::null_mut(),
                    );
                    GdipDrawString(
                        self.gfx,
                        PCWSTR(wide.as_ptr()),
                        -1,
                        font,
                        &layout,
                        fmt,
                        brush as *const GpBrush,
                    );
                    cur_x += bounds.Width;
                }
            }
            if !brush_hi.is_null() {
                GdipDeleteBrush(brush_hi as *mut GpBrush);
            }
            if !brush_norm.is_null() {
                GdipDeleteBrush(brush_norm as *mut GpBrush);
            }
            if !fmt.is_null() {
                GdipDeleteStringFormat(fmt);
            }
            if !font_bold.is_null() {
                GdipDeleteFont(font_bold);
            }
            if !font_reg.is_null() {
                GdipDeleteFont(font_reg);
            }
            GdipDeleteFontFamily(family);
        }
    }

    pub fn draw_text_ellipsized(
        &self,
        text: &str,
        [x, y, w, h]: [f32; 4],
        font_px: f32,
        color: u32,
        bold: bool,
    ) {
        if text.is_empty() || w <= 0.0 || h <= 0.0 || (color >> 24) == 0 {
            return;
        }
        let mut family: *mut GpFontFamily = ptr::null_mut();
        if (unsafe {
            GdipCreateFontFamilyFromName(w!("Segoe UI Variable Text"), ptr::null_mut(), &mut family)
        } != GdipOk
            || family.is_null())
            && (unsafe {
                GdipCreateFontFamilyFromName(w!("Segoe UI"), ptr::null_mut(), &mut family)
            } != GdipOk
                || family.is_null())
        {
            return;
        }

        let style = if bold {
            FontStyleBold.0
        } else {
            FontStyleRegular.0
        };
        let mut font: *mut GpFont = ptr::null_mut();
        let mut fmt: *mut GpStringFormat = ptr::null_mut();
        let mut brush: *mut GpSolidFill = ptr::null_mut();
        unsafe {
            if GdipCreateFont(family, font_px, style, UnitPixel, &mut font) == GdipOk
                && !font.is_null()
                && GdipCreateStringFormat(0, 0, &mut fmt) == GdipOk
                && !fmt.is_null()
                && GdipCreateSolidFill(color, &mut brush) == GdipOk
                && !brush.is_null()
            {
                GdipSetStringFormatAlign(fmt, StringAlignmentNear);
                GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
                GdipSetStringFormatFlags(fmt, StringFormatFlagsNoWrap.0);
                GdipSetStringFormatTrimming(fmt, StringTrimmingEllipsisCharacter);
                let wide = to_wide(text);
                let layout = RectF {
                    X: x,
                    Y: y,
                    Width: w,
                    Height: h,
                };
                GdipDrawString(
                    self.gfx,
                    PCWSTR(wide.as_ptr()),
                    -1,
                    font,
                    &layout,
                    fmt,
                    brush as *const GpBrush,
                );
            }
            if !brush.is_null() {
                GdipDeleteBrush(brush as *mut GpBrush);
            }
            if !fmt.is_null() {
                GdipDeleteStringFormat(fmt);
            }
            if !font.is_null() {
                GdipDeleteFont(font);
            }
            GdipDeleteFontFamily(family);
        }
    }
}

impl Drop for GraphicsCanvas {
    fn drop(&mut self) {
        if !self.gfx.is_null() {
            unsafe { GdipDeleteGraphics(self.gfx) };
        }
        if !self.bitmap.is_null() {
            unsafe { GdipDisposeImage(self.bitmap as *mut GpImage) };
        }
    }
}

fn create_graphics(hdc: HDC) -> Option<*mut GpGraphics> {
    let mut gfx: *mut GpGraphics = ptr::null_mut();
    let status = unsafe { GdipCreateFromHDC(hdc, &mut gfx) };
    if status != GdipOk || gfx.is_null() {
        return None;
    }
    unsafe { GdipSetSmoothingMode(gfx, SmoothingModeAntiAlias) };
    Some(gfx)
}

fn rounded_rect_path([x, y, w, h]: [f32; 4], radius: f32) -> Option<*mut GpPath> {
    let mut path: *mut GpPath = ptr::null_mut();
    if unsafe { GdipCreatePath(FillModeAlternate, &mut path) } != GdipOk || path.is_null() {
        return None;
    }
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.5 {
        unsafe { GdipAddPathRectangle(path, x, y, w, h) };
        return Some(path);
    }
    let d = r * 2.0;
    unsafe {
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
    }
    Some(path)
}

fn rounded_rect_fill_gfx(
    gfx: *mut GpGraphics,
    rect: [f32; 4],
    radius: f32,
    stops: &[u32],
    vertical: bool,
) {
    let [x, y, w, h] = rect;
    if w <= 0.0 || h <= 0.0 || stops.is_empty() {
        return;
    }
    if stops.len() == 1 && (stops[0] >> 24) == 0 {
        return;
    }
    let Some(path) = rounded_rect_path(rect, radius) else {
        return;
    };

    if stops.len() == 1 {
        let mut solid: *mut GpSolidFill = ptr::null_mut();
        if unsafe { GdipCreateSolidFill(stops[0], &mut solid) } == GdipOk && !solid.is_null() {
            unsafe { GdipFillPath(gfx, solid as *mut GpBrush, path) };
            unsafe { GdipDeleteBrush(solid as *mut GpBrush) };
        }
    } else {
        let p1 = PointF { X: x, Y: y };
        let p2 = if vertical {
            PointF { X: x, Y: y + h }
        } else {
            PointF { X: x + w, Y: y }
        };
        let mut grad: *mut GpLineGradient = ptr::null_mut();
        let last = stops[stops.len() - 1];
        if unsafe { GdipCreateLineBrush(&p1, &p2, stops[0], last, WrapModeTileFlipXY, &mut grad) }
            == GdipOk
            && !grad.is_null()
        {
            if stops.len() > 2 {
                let n = stops.len();
                let positions: Vec<f32> = (0..n).map(|i| i as f32 / (n - 1) as f32).collect();
                unsafe {
                    GdipSetLinePresetBlend(grad, stops.as_ptr(), positions.as_ptr(), n as i32)
                };
            }
            unsafe { GdipFillPath(gfx, grad as *mut GpBrush, path) };
            unsafe { GdipDeleteBrush(grad as *mut GpBrush) };
        }
    }

    unsafe { GdipDeletePath(path) };
}

fn rounded_rect_stroke_gfx(
    gfx: *mut GpGraphics,
    rect: [f32; 4],
    radius: f32,
    color: u32,
    width: f32,
) {
    if rect[2] <= 0.0 || rect[3] <= 0.0 || width <= 0.0 || (color >> 24) == 0 {
        return;
    }
    let Some(path) = rounded_rect_path(rect, radius) else {
        return;
    };
    if let Some(pen) = create_round_pen(color, width) {
        unsafe { GdipDrawPath(gfx, pen, path) };
        unsafe { GdipDeletePen(pen) };
    }
    unsafe { GdipDeletePath(path) };
}

fn create_round_pen(color: u32, width: f32) -> Option<*mut GpPen> {
    let mut pen: *mut GpPen = ptr::null_mut();
    if unsafe { GdipCreatePen1(color, width, UnitPixel, &mut pen) } != GdipOk || pen.is_null() {
        return None;
    }
    unsafe {
        GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapRound);
        GdipSetPenLineJoin(pen, LineJoinRound);
    }
    Some(pen)
}

fn draw_glyph_gfx(gfx: *mut GpGraphics, glyph: Glyph, x: f32, y: f32, size: f32, color: u32) {
    let stroke = (size * 0.115).max(1.4);
    let Some(pen) = create_round_pen(color, stroke) else {
        return;
    };

    let cx = x + size * 0.5;
    let cy = y + size * 0.5;
    let s = size;

    unsafe {
        match glyph {
            Glyph::Back => {
                GdipDrawLine(gfx, pen, x + s * 0.78, cy, x + s * 0.22, cy);
                GdipDrawLine(gfx, pen, x + s * 0.46, y + s * 0.24, x + s * 0.20, cy);
                GdipDrawLine(gfx, pen, x + s * 0.46, y + s * 0.76, x + s * 0.20, cy);
            }
            Glyph::Forward => {
                GdipDrawLine(gfx, pen, x + s * 0.22, cy, x + s * 0.78, cy);
                GdipDrawLine(gfx, pen, x + s * 0.54, y + s * 0.24, x + s * 0.80, cy);
                GdipDrawLine(gfx, pen, x + s * 0.54, y + s * 0.76, x + s * 0.80, cy);
            }
            Glyph::Reload => {
                let mut path: *mut GpPath = ptr::null_mut();
                if GdipCreatePath(FillModeAlternate, &mut path) == GdipOk && !path.is_null() {
                    let inset = s * 0.18;
                    GdipAddPathArc(
                        path,
                        x + inset,
                        y + inset,
                        s - inset * 2.0,
                        s - inset * 2.0,
                        35.0,
                        285.0,
                    );
                    GdipDrawPath(gfx, pen, path);
                    GdipDeletePath(path);
                }
                let ax = x + s * 0.79;
                let ay = y + s * 0.30;
                GdipDrawLine(gfx, pen, ax - s * 0.18, ay + s * 0.04, ax, ay);
                GdipDrawLine(gfx, pen, ax - s * 0.03, ay - s * 0.17, ax, ay);
            }
            Glyph::Home => {
                GdipDrawLine(gfx, pen, x + s * 0.16, y + s * 0.48, cx, y + s * 0.18);
                GdipDrawLine(gfx, pen, cx, y + s * 0.18, x + s * 0.84, y + s * 0.48);
                GdipDrawLine(
                    gfx,
                    pen,
                    x + s * 0.26,
                    y + s * 0.43,
                    x + s * 0.26,
                    y + s * 0.82,
                );
                GdipDrawLine(
                    gfx,
                    pen,
                    x + s * 0.74,
                    y + s * 0.43,
                    x + s * 0.74,
                    y + s * 0.82,
                );
                GdipDrawLine(
                    gfx,
                    pen,
                    x + s * 0.26,
                    y + s * 0.82,
                    x + s * 0.74,
                    y + s * 0.82,
                );
            }
            Glyph::Stop | Glyph::Close => {
                let pad = s * 0.25;
                GdipDrawLine(gfx, pen, x + pad, y + pad, x + s - pad, y + s - pad);
                GdipDrawLine(gfx, pen, x + s - pad, y + pad, x + pad, y + s - pad);
            }
            Glyph::Lock => {
                let mut path: *mut GpPath = ptr::null_mut();
                if GdipCreatePath(FillModeAlternate, &mut path) == GdipOk && !path.is_null() {
                    GdipAddPathArc(
                        path,
                        x + s * 0.30,
                        y + s * 0.16,
                        s * 0.40,
                        s * 0.40,
                        180.0,
                        180.0,
                    );
                    GdipDrawPath(gfx, pen, path);
                    GdipDeletePath(path);
                }
                GdipDrawLine(
                    gfx,
                    pen,
                    x + s * 0.30,
                    y + s * 0.36,
                    x + s * 0.30,
                    y + s * 0.46,
                );
                GdipDrawLine(
                    gfx,
                    pen,
                    x + s * 0.70,
                    y + s * 0.36,
                    x + s * 0.70,
                    y + s * 0.46,
                );
                rounded_rect_stroke_gfx(
                    gfx,
                    [x + s * 0.22, y + s * 0.46, s * 0.56, s * 0.38],
                    s * 0.08,
                    color,
                    stroke,
                );
            }
            Glyph::Shield => {
                let mut path: *mut GpPath = ptr::null_mut();
                if GdipCreatePath(FillModeAlternate, &mut path) == GdipOk && !path.is_null() {
                    let top_y = y + s * 0.16;
                    let mid_y = y + s * 0.52;
                    let bot_y = y + s * 0.86;
                    let left_x = x + s * 0.22;
                    let right_x = x + s * 0.78;
                    GdipAddPathLine(path, cx, top_y, right_x, y + s * 0.28);
                    GdipAddPathLine(path, right_x, y + s * 0.28, right_x, mid_y);
                    GdipAddPathLine(path, right_x, mid_y, cx, bot_y);
                    GdipAddPathLine(path, cx, bot_y, left_x, mid_y);
                    GdipAddPathLine(path, left_x, mid_y, left_x, y + s * 0.28);
                    GdipClosePathFigure(path);
                    GdipDrawPath(gfx, pen, path);
                    GdipDeletePath(path);
                }
                GdipDrawEllipse(gfx, pen, cx - s * 0.08, cy - s * 0.06, s * 0.16, s * 0.16);
            }
            Glyph::Menu => {
                let lx = x + s * 0.22;
                let rx = x + s * 0.78;
                GdipDrawLine(gfx, pen, lx, y + s * 0.30, rx, y + s * 0.30);
                GdipDrawLine(gfx, pen, lx, cy, rx, cy);
                GdipDrawLine(gfx, pen, lx, y + s * 0.70, rx, y + s * 0.70);
            }
            Glyph::Gear => {
                let r_outer = s * 0.35;
                let r_tooth = s * 0.26;
                GdipDrawEllipse(gfx, pen, cx - s * 0.13, cy - s * 0.13, s * 0.26, s * 0.26);
                for k in 0..8 {
                    let angle = (k as f32) * core::f32::consts::FRAC_PI_4;
                    let (sin_a, cos_a) = angle.sin_cos();
                    GdipDrawLine(
                        gfx,
                        pen,
                        cx + cos_a * r_tooth,
                        cy + sin_a * r_tooth,
                        cx + cos_a * r_outer,
                        cy + sin_a * r_outer,
                    );
                }
            }
            Glyph::Info => {
                let pad = s * 0.16;
                GdipDrawEllipse(gfx, pen, x + pad, y + pad, s - pad * 2.0, s - pad * 2.0);
                GdipDrawLine(gfx, pen, cx, y + s * 0.32, cx, y + s * 0.34);
                GdipDrawLine(gfx, pen, cx, y + s * 0.47, cx, y + s * 0.70);
            }
            Glyph::Power => {
                let mut path: *mut GpPath = ptr::null_mut();
                if GdipCreatePath(FillModeAlternate, &mut path) == GdipOk && !path.is_null() {
                    let pad = s * 0.20;
                    GdipAddPathArc(
                        path,
                        x + pad,
                        y + pad,
                        s - pad * 2.0,
                        s - pad * 2.0,
                        -52.0,
                        284.0,
                    );
                    GdipDrawPath(gfx, pen, path);
                    GdipDeletePath(path);
                }
                GdipDrawLine(gfx, pen, cx, y + s * 0.16, cx, cy);
            }
            Glyph::Plus => {
                GdipDrawLine(gfx, pen, cx, y + s * 0.22, cx, y + s * 0.78);
                GdipDrawLine(gfx, pen, x + s * 0.22, cy, x + s * 0.78, cy);
            }
            Glyph::Minimize => {
                GdipDrawLine(gfx, pen, x + s * 0.16, cy, x + s * 0.84, cy);
            }
            Glyph::Maximize => {
                rounded_rect_stroke_gfx(
                    gfx,
                    [x + s * 0.16, y + s * 0.16, s * 0.68, s * 0.68],
                    s * 0.08,
                    color,
                    stroke,
                );
            }
            Glyph::Restore => {
                rounded_rect_stroke_gfx(
                    gfx,
                    [x + s * 0.14, y + s * 0.30, s * 0.56, s * 0.56],
                    s * 0.06,
                    color,
                    stroke,
                );
                let bx1 = x + s * 0.30;
                let by1 = y + s * 0.14;
                let bx2 = x + s * 0.86;
                let by2 = y + s * 0.70;
                GdipDrawLine(gfx, pen, bx1, by1 + s * 0.16, bx1, by1);
                GdipDrawLine(gfx, pen, bx1, by1, bx2, by1);
                GdipDrawLine(gfx, pen, bx2, by1, bx2, by2);
                GdipDrawLine(gfx, pen, bx2 - s * 0.16, by2, bx2, by2);
            }
            Glyph::ChevronDown => {
                GdipDrawLine(gfx, pen, x + s * 0.22, y + s * 0.36, cx, y + s * 0.64);
                GdipDrawLine(gfx, pen, cx, y + s * 0.64, x + s * 0.78, y + s * 0.36);
            }
            Glyph::Puzzle => {
                rounded_rect_stroke_gfx(
                    gfx,
                    [x + s * 0.18, y + s * 0.28, s * 0.56, s * 0.54],
                    s * 0.08,
                    color,
                    stroke,
                );
                GdipDrawEllipse(gfx, pen, cx - s * 0.12, y + s * 0.12, s * 0.20, s * 0.18);
                GdipDrawEllipse(gfx, pen, x + s * 0.72, cy - s * 0.04, s * 0.16, s * 0.18);
            }
            Glyph::Check => {
                GdipDrawLine(
                    gfx,
                    pen,
                    x + s * 0.20,
                    y + s * 0.52,
                    x + s * 0.42,
                    y + s * 0.74,
                );
                GdipDrawLine(
                    gfx,
                    pen,
                    x + s * 0.42,
                    y + s * 0.74,
                    x + s * 0.80,
                    y + s * 0.28,
                );
            }
            Glyph::Globe => {
                let d = s * 0.68;
                let gx = x + s * 0.16;
                let gy = y + s * 0.16;
                GdipDrawEllipse(gfx, pen, gx, gy, d, d);
                GdipDrawEllipse(gfx, pen, x + s * 0.34, gy, s * 0.32, d);
                GdipDrawLine(gfx, pen, gx + s * 0.03, cy, gx + d - s * 0.03, cy);
            }
            Glyph::Search => {
                let d = s * 0.48;
                GdipDrawEllipse(gfx, pen, x + s * 0.16, y + s * 0.16, d, d);
                GdipDrawLine(
                    gfx,
                    pen,
                    x + s * 0.57,
                    y + s * 0.57,
                    x + s * 0.84,
                    y + s * 0.84,
                );
            }
            Glyph::Activity => {
                GdipDrawLine(gfx, pen, x + s * 0.10, cy, x + s * 0.28, cy);
                GdipDrawLine(gfx, pen, x + s * 0.28, cy, x + s * 0.40, y + s * 0.22);
                GdipDrawLine(
                    gfx,
                    pen,
                    x + s * 0.40,
                    y + s * 0.22,
                    x + s * 0.58,
                    y + s * 0.78,
                );
                GdipDrawLine(gfx, pen, x + s * 0.58, y + s * 0.78, x + s * 0.70, cy);
                GdipDrawLine(gfx, pen, x + s * 0.70, cy, x + s * 0.90, cy);
            }
            Glyph::Moon => {
                let mut path = ptr::null_mut();
                if GdipCreatePath(FillModeAlternate, &mut path) == GdipOk && !path.is_null() {
                    GdipAddPathArc(
                        path,
                        x + s * 0.16,
                        y + s * 0.14,
                        s * 0.70,
                        s * 0.72,
                        45.0,
                        250.0,
                    );
                    GdipAddPathArc(
                        path,
                        x + s * 0.34,
                        y + s * 0.18,
                        s * 0.50,
                        s * 0.54,
                        285.0,
                        -180.0,
                    );
                    GdipClosePathFigure(path);
                    GdipDrawPath(gfx, pen, path);
                    GdipDeletePath(path);
                }
            }
            Glyph::Pin => {
                if let Some(path) = pin_head_path(x, y, s) {
                    GdipDrawPath(gfx, pen, path);
                    GdipDeletePath(path);
                }
                GdipDrawLine(gfx, pen, cx, y + s * 0.62, cx, y + s * 0.88);
            }
            Glyph::Clock => {
                let pad = s * 0.16;
                GdipDrawEllipse(gfx, pen, x + pad, y + pad, s - pad * 2.0, s - pad * 2.0);
                GdipDrawLine(gfx, pen, cx, y + s * 0.28, cx, cy);
                GdipDrawLine(gfx, pen, cx, cy, x + s * 0.68, cy + s * 0.10);
            }
            Glyph::Tab => {
                rounded_rect_stroke_gfx(
                    gfx,
                    [x + s * 0.15, y + s * 0.22, s * 0.70, s * 0.56],
                    s * 0.10,
                    color,
                    stroke,
                );
                GdipDrawLine(
                    gfx,
                    pen,
                    x + s * 0.16,
                    y + s * 0.40,
                    x + s * 0.84,
                    y + s * 0.40,
                );
                GdipDrawLine(
                    gfx,
                    pen,
                    x + s * 0.46,
                    y + s * 0.22,
                    x + s * 0.46,
                    y + s * 0.40,
                );
            }
            Glyph::Star => {
                let mut path: *mut GpPath = ptr::null_mut();
                if GdipCreatePath(FillModeAlternate, &mut path) == GdipOk && !path.is_null() {
                    let r_out = s * 0.36;
                    let r_in = s * 0.16;
                    let mut pts = [(0.0f32, 0.0f32); 10];
                    for (k, pt) in pts.iter_mut().enumerate() {
                        let angle = -core::f32::consts::FRAC_PI_2
                            + (k as f32) * (core::f32::consts::PI / 5.0);
                        let r = if k % 2 == 0 { r_out } else { r_in };
                        let (sin_a, cos_a) = angle.sin_cos();
                        *pt = (cx + cos_a * r, cy + sin_a * r);
                    }
                    for k in 0..10 {
                        let (x1, y1) = pts[k];
                        let (x2, y2) = pts[(k + 1) % 10];
                        GdipAddPathLine(path, x1, y1, x2, y2);
                    }
                    GdipClosePathFigure(path);
                    GdipDrawPath(gfx, pen, path);
                    GdipDeletePath(path);
                }
            }
        }
        GdipDeletePen(pen);
    }
}

fn split_highlight_spans<'a>(text: &'a str, query: &str) -> Vec<(&'a str, bool)> {
    let q = query.trim();
    if q.is_empty() {
        return vec![(text, false)];
    }
    if text.is_ascii() && q.is_ascii() {
        let lower_t = text.to_ascii_lowercase();
        let lower_q = q.to_ascii_lowercase();
        if let Some(idx) = lower_t.find(&lower_q) {
            let mut out = Vec::with_capacity(3);
            if idx > 0 {
                out.push((&text[..idx], false));
            }
            out.push((&text[idx..idx + lower_q.len()], true));
            if idx + lower_q.len() < text.len() {
                out.push((&text[idx + lower_q.len()..], false));
            }
            return out;
        }
    }
    vec![(text, false)]
}

fn pin_head_path(x: f32, y: f32, s: f32) -> Option<*mut GpPath> {
    let mut path: *mut GpPath = ptr::null_mut();
    if unsafe { GdipCreatePath(FillModeAlternate, &mut path) } != GdipOk || path.is_null() {
        return None;
    }
    unsafe {
        GdipAddPathLine(path, x + s * 0.30, y + s * 0.16, x + s * 0.70, y + s * 0.16);
        GdipAddPathLine(path, x + s * 0.70, y + s * 0.16, x + s * 0.63, y + s * 0.44);
        GdipAddPathLine(path, x + s * 0.63, y + s * 0.44, x + s * 0.78, y + s * 0.62);
        GdipAddPathLine(path, x + s * 0.78, y + s * 0.62, x + s * 0.22, y + s * 0.62);
        GdipAddPathLine(path, x + s * 0.22, y + s * 0.62, x + s * 0.37, y + s * 0.44);
        GdipClosePathFigure(path);
    }
    Some(path)
}

fn draw_filled_pin_gfx(gfx: *mut GpGraphics, x: f32, y: f32, s: f32, stops: &[u32]) {
    if s <= 0.0 || stops.is_empty() {
        return;
    }
    if let Some(path) = pin_head_path(x, y, s) {
        let p1 = PointF { X: x, Y: y };
        let p2 = PointF { X: x + s, Y: y + s };
        let mut grad: *mut GpLineGradient = ptr::null_mut();
        let last = stops[stops.len() - 1];
        if unsafe { GdipCreateLineBrush(&p1, &p2, stops[0], last, WrapModeTileFlipXY, &mut grad) }
            == GdipOk
            && !grad.is_null()
        {
            if stops.len() > 2 {
                let n = stops.len();
                let positions: Vec<f32> = (0..n).map(|i| i as f32 / (n - 1) as f32).collect();
                unsafe {
                    GdipSetLinePresetBlend(grad, stops.as_ptr(), positions.as_ptr(), n as i32)
                };
            }
            unsafe { GdipFillPath(gfx, grad as *mut GpBrush, path) };
            unsafe { GdipDeleteBrush(grad as *mut GpBrush) };
        }
        unsafe { GdipDeletePath(path) };
    }
    if let Some(pen) = create_round_pen(stops[stops.len() / 2], (s * 0.11).max(1.4)) {
        let cx = x + s * 0.5;
        unsafe {
            GdipDrawLine(gfx, pen, cx, y + s * 0.60, cx, y + s * 0.88);
            GdipDeletePen(pen);
        }
    }
}
