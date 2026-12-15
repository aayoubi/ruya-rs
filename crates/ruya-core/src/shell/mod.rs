//! Tray clicks and .ico parsing (C#: `Ruya.Core/Shell`).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayAction {
    None,
    Toggle,
    Menu,
}

const WM_CONTEXTMENU: u32 = 0x007B;
const WM_LBUTTONUP: u32 = 0x0202;
const NIN_KEYSELECT: u32 = 0x0401;

impl TrayAction {
    /// What a tray-icon notification means (NOTIFYICON_VERSION_4: the low word of lParam is the
    /// event). A left click shows or hides the panel, like the show/hide hotkey; the menu opens on
    /// right click and from the keyboard.
    pub fn decode(lparam: u32) -> TrayAction {
        match lparam & 0xFFFF {
            WM_LBUTTONUP => TrayAction::Toggle,
            // NIN_SELECT (which follows WM_LBUTTONUP) and double clicks do nothing: a second action
            // would undo the first.
            WM_CONTEXTMENU | NIN_KEYSELECT => TrayAction::Menu,
            _ => TrayAction::None,
        }
    }
}

/// One image of an .ico file: its pixel size and where its bytes (PNG or DIB) are in the file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct IcoImage {
    pub size: u32,
    pub offset: usize,
    pub length: usize,
}

impl IcoImage {
    /// The smallest square image at least `size` pixels wide (Windows scales it down cleanly), or
    /// the largest if none is that big. None when the bytes are not a well-formed icon.
    pub fn pick(ico: &[u8], size: u32) -> Option<IcoImage> {
        let u16_at = |i: usize| u16::from_le_bytes([ico[i], ico[i + 1]]);
        let i32_at = |i: usize| i32::from_le_bytes([ico[i], ico[i + 1], ico[i + 2], ico[i + 3]]);
        if ico.len() < 6 || u16_at(2) != 1 {
            return None;
        }
        let count = u16_at(4) as usize;
        if count == 0 || ico.len() < 6 + 16 * count {
            return None;
        }
        let (mut best, mut largest): (Option<IcoImage>, Option<IcoImage>) = (None, None);
        for i in 0..count {
            let e = 6 + 16 * i;
            let w = if ico[e] == 0 { 256 } else { ico[e] as u32 };
            let length = i32_at(e + 8);
            let offset = i32_at(e + 12);
            if length <= 0 || offset < 0 || offset as i64 + length as i64 > ico.len() as i64 {
                return None;
            }
            let img = IcoImage { size: w, offset: offset as usize, length: length as usize };
            if w >= size && best.is_none_or(|b| w < b.size) {
                best = Some(img);
            }
            if largest.is_none_or(|l| w > l.size) {
                largest = Some(img);
            }
        }
        best.or(largest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case(0x0202, TrayAction::Toggle)]
    #[case(0x007B, TrayAction::Menu)]
    #[case(0x0401, TrayAction::Menu)]
    #[case(0x0400, TrayAction::None)]
    #[case(0x0203, TrayAction::None)]
    #[case(0x0201, TrayAction::None)]
    #[case(0x0200, TrayAction::None)]
    fn notification_maps_to_action(#[case] n: u32, #[case] expected: TrayAction) {
        assert_eq!(expected, TrayAction::decode(n));
    }

    #[test]
    fn decode_reads_the_low_word_version_four_puts_the_icon_id_in_the_high_word() {
        assert_eq!(TrayAction::Toggle, TrayAction::decode(0x0001_0202));
    }

    /// An .ico directory: 6-byte header, then one 16-byte entry per image (width 0 means 256).
    fn ico(images: &[(u32, i32)]) -> Vec<u8> {
        let mut b = vec![0, 0, 1, 0, images.len() as u8, 0];
        let mut offset = 6 + 16 * images.len() as i32;
        for &(size, length) in images {
            let s = if size >= 256 { 0 } else { size as u8 };
            b.extend([s, s, 0, 0, 1, 0, 32, 0]);
            b.extend(length.to_le_bytes());
            b.extend(offset.to_le_bytes());
            offset += length;
        }
        b.resize(offset as usize, 0);
        b
    }

    fn ruya() -> Vec<u8> {
        ico(&[(16, 10), (20, 11), (24, 12), (32, 13), (48, 14), (256, 15)])
    }

    #[rstest]
    #[case(16, 16)]
    #[case(20, 20)]
    #[case(22, 24)]
    #[case(40, 48)]
    #[case(300, 256)]
    fn pick_chooses_the_best_image_for_the_size(#[case] wanted: u32, #[case] expected: u32) {
        assert_eq!(expected, IcoImage::pick(&ruya(), wanted).unwrap().size);
    }

    #[test]
    fn pick_returns_where_the_image_bytes_are() {
        let img = IcoImage::pick(&ruya(), 20).unwrap();
        assert_eq!(6 + 16 * 6 + 10, img.offset);
        assert_eq!(11, img.length);
    }

    #[test]
    fn pick_rejects_what_is_not_an_icon() {
        assert_eq!(None, IcoImage::pick(&[], 16));
        assert_eq!(None, IcoImage::pick(&[0, 0, 2, 0, 1, 0], 16));
        assert_eq!(None, IcoImage::pick(&ico(&[(16, 10)])[..20], 16));
        let mut past = ico(&[(16, 10)]);
        past[14] = 99;
        assert_eq!(None, IcoImage::pick(&past, 16));
    }
}
