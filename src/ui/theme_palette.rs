use windows::Win32::Foundation::COLORREF;

use crate::ui::theme::EffectiveTheme;

#[derive(Clone, Copy, Debug)]
pub struct CandyPalette {
    pub toolbar_gradient: [u32; 3],
    pub pill_bg: u32,
    pub pill_border: u32,
    pub island_highlight: u32,
    pub island_shadow: u32,
    pub toolbar_top_highlight: u32,
    pub toolbar_bottom_border: u32,
    pub tab_strip_bottom_border: u32,
    pub tab_active_highlight: u32,
    pub address_bg: u32,
    pub address_focus_border: u32,
    pub address_text: u32,
    pub hover_glow: u32,
    pub btn_pressed: u32,
    pub win_btn_hover: u32,
    pub win_close_hover: u32,
    pub accent_gradient: [u32; 3],
    pub warn_gradient: [u32; 3],
    pub warn_banner_bg: u32,
    pub warn_banner_border: u32,
    pub warn_text: u32,
    pub icon_on_accent: u32,
    pub icon_neutral: u32,
    pub icon_disabled: u32,
    #[allow(dead_code)]
    pub window_border: u32,
    pub popup_gradient: [u32; 2],
    pub popup_border: u32,
    pub popup_divider: u32,
    pub popup_text: u32,
    pub popup_hover_text: u32,
    pub popup_hover_alpha: f32,
    pub tab_active: u32,
    pub tab_active_border: u32,
    pub tab_inactive: u32,
    pub tab_inactive_border: u32,
    pub tab_hover: u32,
    pub top_match_bg: u32,
    #[allow(dead_code)]
    pub tab_close_hover: u32,
    pub text_muted: u32,
    #[allow(dead_code)]
    pub scrollbar_thumb: u32,
    #[allow(dead_code)]
    pub scrollbar_track: u32,
}

pub const LIGHT_PALETTE: CandyPalette = CandyPalette {
    toolbar_gradient: [0xFFF8_E8FF, 0xFFFF_D6E8, 0xFFFF_E9D6],
    pill_bg: 0xB3FF_FFFF,
    pill_border: 0xCCFF_B3D1,
    island_highlight: 0x22FF_FFFF,
    island_shadow: 0x2200_0000,
    toolbar_top_highlight: 0x59FF_FFFF,
    toolbar_bottom_border: 0x3DFF_B3D1,
    tab_strip_bottom_border: 0x0F00_0000,
    tab_active_highlight: 0x80FF_FFFF,
    address_bg: 0xFFFF_FFFF,
    address_focus_border: 0xFFFF_7EB3,
    address_text: 0xFF2A_1B3D,
    hover_glow: 0x33FF_7EB3,
    btn_pressed: 0x80FF_B3D1,
    win_btn_hover: 0x40FF_FFFF,
    win_close_hover: 0xFFFF_4DA6,
    accent_gradient: [0xFFA5_6EFF, 0xFFFF_7EB3, 0xFFFF_A07A],
    warn_gradient: [0xFFFF_7A59, 0xFFFF_4D6D, 0xFFD9_2654],
    warn_banner_bg: 0x26FF_3B5C,
    warn_banner_border: 0xCCFF_4D6D,
    warn_text: 0xFFB8_143A,
    icon_on_accent: 0xFFFF_FFFF,
    icon_neutral: 0xFF3D_2A52,
    icon_disabled: 0x4D3D_2A52,
    window_border: 0xFFFF_D6E8,
    popup_gradient: [0xFFFF_FFFF, 0xFFFF_F0F7],
    popup_border: 0xFFFF_B3D1,
    popup_divider: 0x66FF_B3D1,
    popup_text: 0xFF2A_1B3D,
    popup_hover_text: 0xFFFF_FFFF,
    popup_hover_alpha: 0.90,
    tab_active: 0xE6FF_FFFF,
    tab_active_border: 0xFFFF_7EB3,
    tab_inactive: 0x52FF_FFFF,
    tab_inactive_border: 0x4DFF_B3D1,
    tab_hover: 0x99FF_FFFF,
    top_match_bg: 0xCCF2_E5FF,
    tab_close_hover: 0x33FF_4DA6,
    text_muted: 0xFF6B_4C7A,
    scrollbar_thumb: 0xFFFF_B3D1,
    scrollbar_track: 0xFFF8_E8FF,
};

pub const DARK_PALETTE: CandyPalette = CandyPalette {
    toolbar_gradient: [0xFF1B_1230, 0xFF2A_1B3D, 0xFF3A_1F3A],
    pill_bg: 0x14FF_FFFF,
    pill_border: 0xFF5C_3A6E,
    island_highlight: 0x22FF_FFFF,
    island_shadow: 0x4400_0000,
    toolbar_top_highlight: 0x0AFF_FFFF,
    toolbar_bottom_border: 0x4D5C_3A6E,
    tab_strip_bottom_border: 0x665C_3A6E,
    tab_active_highlight: 0x33FF_FFFF,
    address_bg: 0xFF2A_1B3D,
    address_focus_border: 0xFFFF_4DA6,
    address_text: 0xFFF5_E6FF,
    hover_glow: 0x4DFF_4DA6,
    btn_pressed: 0x33FF_B3D1,
    win_btn_hover: 0x14FF_FFFF,
    win_close_hover: 0xFFFF_4DA6,
    accent_gradient: [0xFF7B_3FFF, 0xFFFF_4DA6, 0xFFFF_7F6A],
    warn_gradient: [0xFFFF_6B4A, 0xFFE6_3950, 0xFFB8_1D3B],
    warn_banner_bg: 0x33FF_4D6D,
    warn_banner_border: 0xCCFF_6B6B,
    warn_text: 0xFFFF_A3B1,
    icon_on_accent: 0xFFFF_FFFF,
    icon_neutral: 0xFFE8_D8FF,
    icon_disabled: 0x40FF_FFFF,
    window_border: 0xFF5C_3A6E,
    popup_gradient: [0xFF2A_1B3D, 0xFF1A_1029],
    popup_border: 0xFF5C_3A6E,
    popup_divider: 0x995C_3A6E,
    popup_text: 0xFFF5_E6FF,
    popup_hover_text: 0xFFFF_FFFF,
    popup_hover_alpha: 0.28,
    tab_active: 0x2AFF_FFFF,
    tab_active_border: 0xFFFF_4DA6,
    tab_inactive: 0x08FF_FFFF,
    tab_inactive_border: 0x4D5C_3A6E,
    tab_hover: 0x14FF_FFFF,
    top_match_bg: 0xFF38_224A,
    tab_close_hover: 0x33FF_4DA6,
    text_muted: 0xFFC9_B3E0,
    scrollbar_thumb: 0xFF5C_3A6E,
    scrollbar_track: 0xFF1A_1029,
};

pub fn palette_for(effective: EffectiveTheme) -> &'static CandyPalette {
    match effective {
        EffectiveTheme::Light => &LIGHT_PALETTE,
        EffectiveTheme::Dark => &DARK_PALETTE,
    }
}

/// Converts a `0xAARRGGBB` ARGB color to a Win32 `COLORREF` (`0x00BBGGRR`).
pub const fn argb_to_colorref(argb: u32) -> COLORREF {
    let r = (argb >> 16) & 0xFF;
    let g = (argb >> 8) & 0xFF;
    let b = argb & 0xFF;
    COLORREF(r | (g << 8) | (b << 16))
}

/// Scales the alpha channel of an ARGB color by `factor` in `0.0..=1.0`.
pub fn scale_alpha(argb: u32, factor: f32) -> u32 {
    let base_alpha = ((argb >> 24) & 0xFF) as f32;
    let alpha = (base_alpha * factor.clamp(0.0, 1.0)).round() as u32;
    (argb & 0x00FF_FFFF) | (alpha << 24)
}

/// Linearly interpolates between two `0xAARRGGBB` ARGB colors.
pub fn lerp_argb(from: u32, to: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let blend = |shift: u32| -> u32 {
        let a = ((from >> shift) & 0xFF) as f32;
        let b = ((to >> shift) & 0xFF) as f32;
        (a + (b - a) * t).round() as u32
    };
    (blend(24) << 24) | (blend(16) << 16) | (blend(8) << 8) | blend(0)
}
