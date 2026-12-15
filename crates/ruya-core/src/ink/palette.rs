/// One ink preset: its draw-mode letter, its name and colour.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct InkColour {
    pub key: char,
    pub name: &'static str,
    pub hex: &'static str,
}

const fn c(key: char, name: &'static str, hex: &'static str) -> InkColour {
    InkColour { key, name, hex }
}

/// The ink presets: the panel's swatches and, in draw mode, one letter each.
pub struct InkPalette;

impl InkPalette {
    pub const COLOURS: [InkColour; 10] = [
        c('R', "red", "#FF3B30"),
        c('O', "orange", "#FF9500"),
        c('Y', "yellow", "#FFD60A"),
        c('G', "green", "#34C759"),
        c('C', "light blue", "#32ADE6"),
        c('B', "blue", "#0A84FF"),
        c('P', "purple", "#BF5AF2"),
        c('M', "pink", "#FF2D55"),
        c('W', "white", "#FFFFFF"),
        c('K', "black", "#000000"), // K for black, as in printing: B is blue
    ];

    pub fn hexes() -> impl Iterator<Item = &'static str> {
        Self::COLOURS.iter().map(|c| c.hex)
    }

    /// The colour a letter picks (either case), or None.
    pub fn hex_for(key: char) -> Option<&'static str> {
        let k = key.to_ascii_uppercase();
        Self::COLOURS.iter().find(|c| c.key == k).map(|c| c.hex)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ink_palette_letters_and_hexes() {
        let pairs: Vec<(char, &str)> = InkPalette::COLOURS.iter().map(|c| (c.key, c.hex)).collect();
        assert_eq!(
            vec![
                ('R', "#FF3B30"),
                ('O', "#FF9500"),
                ('Y', "#FFD60A"),
                ('G', "#34C759"),
                ('C', "#32ADE6"),
                ('B', "#0A84FF"),
                ('P', "#BF5AF2"),
                ('M', "#FF2D55"),
                ('W', "#FFFFFF"),
                ('K', "#000000")
            ],
            pairs
        );
        assert_eq!(Some("#0A84FF"), InkPalette::hex_for('b'));
        assert_eq!(Some("#000000"), InkPalette::hex_for('K'));
        assert_eq!(None, InkPalette::hex_for('Q'));
    }
}
