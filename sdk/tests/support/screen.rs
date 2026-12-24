//! A terminal for tests: it takes what the display writes and says what is on the screen.

/// A terminal of so many columns that knows what the display uses: text, the carriage return,
/// the line feed, the backspace, up, erase to the end of the line and of the screen. Lines that are longer
/// than it is wide go on in the next row, as they do.
#[derive(Default)]
pub struct Screen {
    pub rows: Vec<Vec<char>>,
    pub at: (usize, usize),
    pub columns: usize,
    pub cursor_hidden: bool,
}

impl Screen {
    pub fn new(columns: usize) -> Screen {
        Screen { columns, ..Screen::default() }
    }

    pub fn write(&mut self, text: &str) {
        let mut rest = text.chars();
        while let Some(c) = rest.next() {
            while self.rows.len() <= self.at.0 {
                self.rows.push(Vec::new());
            }
            match c {
                '\r' => self.at.1 = 0,
                '\x08' => self.at.1 = self.at.1.saturating_sub(1),
                '\n' => self.at.0 += 1,
                '\x1b' => {
                    assert_eq!(rest.next(), Some('['));
                    let mut numbers = String::new();
                    let end = loop {
                        match rest.next().unwrap() {
                            c if c.is_ascii_alphabetic() => break c,
                            c => numbers.push(c),
                        }
                    };
                    match (end, numbers.as_str()) {
                        ('m', _) | ('h' | 'l', "?2026") => {}
                        ('h', "?25") => self.cursor_hidden = false,
                        ('l', "?25") => self.cursor_hidden = true,
                        ('A', up) => self.at.0 -= up.parse::<usize>().unwrap(),
                        ('K', "") => self.rows[self.at.0].truncate(self.at.1),
                        ('J', "") => {
                            self.rows[self.at.0].truncate(self.at.1);
                            self.rows.truncate(self.at.0 + 1);
                        }
                        other => panic!("{other:?}"),
                    }
                }
                c => {
                    assert!(!c.is_control());
                    if self.at.1 == self.columns {
                        self.at = (self.at.0 + 1, 0);
                        self.write(&c.to_string());
                        continue;
                    }
                    let row = &mut self.rows[self.at.0];
                    row.resize(row.len().max(self.at.1), ' ');
                    match row.get_mut(self.at.1) {
                        Some(cell) => *cell = c,
                        None => row.push(c),
                    }
                    self.at.1 += 1;
                }
            }
        }
    }

    pub fn shows(&self) -> String {
        let rows: Vec<String> = self.rows.iter().map(|row| row.iter().collect::<String>().trim_end().to_string()).collect();
        rows.join("\n").trim_end().to_string() + "\n"
    }
}
