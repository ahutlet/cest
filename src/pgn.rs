use std::io::{self, BufRead};

/// A game as written in a PGN file: its tags and its main line in SAN.
/// Comments, variations, NAGs and move numbers are dropped.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Game {
    pub tags: Vec<(String, String)>,
    pub moves: Vec<String>,
}

impl Game {
    pub fn tag(&self, name: &str) -> Option<&str> {
        self.tags
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Reads games one at a time from a PGN stream.
pub struct Reader<R> {
    input: R,
    line: String,
    pending_tag: Option<(String, String)>,
}

impl<R: BufRead> Reader<R> {
    pub fn new(input: R) -> Self {
        Reader {
            input,
            line: String::new(),
            pending_tag: None,
        }
    }
}

impl<R: BufRead> Iterator for Reader<R> {
    type Item = io::Result<Game>;

    fn next(&mut self) -> Option<io::Result<Game>> {
        let mut game = Game::default();
        game.tags.extend(self.pending_tag.take());
        let mut comment = false;
        let mut variation = 0;
        let mut in_movetext = false;
        loop {
            self.line.clear();
            match self.input.read_line(&mut self.line) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => return Some(Err(e)),
            }
            let line = self.line.trim();
            if !comment && variation == 0 && line.starts_with('[') {
                let Some(tag) = parse_tag(line) else { continue };
                if !in_movetext {
                    game.tags.push(tag);
                    continue;
                }
                self.pending_tag = Some(tag);
                return Some(Ok(game));
            }
            if line.is_empty() || line.starts_with('%') {
                continue;
            }
            in_movetext = true;
            let mut word = String::new();
            for c in line.chars().chain([' ']) {
                if comment {
                    comment = c != '}';
                    continue;
                }
                if c.is_whitespace() || matches!(c, '{' | '(' | ')' | ';') {
                    if variation == 0 {
                        push_move(&mut game.moves, &word);
                    }
                    word.clear();
                }
                match c {
                    '{' => comment = true,
                    '(' => variation += 1,
                    ')' => variation = (variation - 1).max(0),
                    ';' if variation == 0 => break,
                    c if c.is_whitespace() => {}
                    c => word.push(c),
                }
            }
        }
        (!game.tags.is_empty() || !game.moves.is_empty()).then_some(Ok(game))
    }
}

fn parse_tag(line: &str) -> Option<(String, String)> {
    let inner = line.strip_prefix('[')?.strip_suffix(']')?;
    let (name, value) = inner.split_once(' ')?;
    let value = value.trim().strip_prefix('"')?.strip_suffix('"')?;
    Some((
        name.to_string(),
        value.replace("\\\"", "\"").replace("\\\\", "\\"),
    ))
}

/// Keeps a word if it is a move: not a result, a NAG or a move number. A
/// number glued to its move (`12.e4`, `3...Nf6`) is cut off.
fn push_move(moves: &mut Vec<String>, word: &str) {
    if word.starts_with('$') || matches!(word, "1-0" | "0-1" | "1/2-1/2" | "*") {
        return;
    }
    let word = match word.rfind('.') {
        Some(i) if word[..i].bytes().all(|b| b.is_ascii_digit() || b == b'.') => &word[i + 1..],
        _ => word,
    };
    if !word.is_empty() {
        moves.push(word.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_GAMES: &str = r#"[Event "Rated Blitz game"]
[Site "https://lichess.org/abcd1234"]
[WhiteElo "2210"]

1. e4 { [%eval 0.2] [%clk 0:03:00] } 1... e5 2. Nf3 $1 (2. f4 exf4) 2... Nc6
3. Bb5 a6 1-0

[Event "Rated Rapid game"]
[Site "https://lichess.org/efgh5678"]

1. d4 d5 ; a comment to the end of the line
2. c4 { a comment
over two lines } dxc4 0-1
"#;

    #[test]
    fn reads_tags_and_main_line() {
        let games: Vec<Game> = Reader::new(TWO_GAMES.as_bytes())
            .map(Result::unwrap)
            .collect();
        assert_eq!(games.len(), 2);
        assert_eq!(games[0].tag("Site"), Some("https://lichess.org/abcd1234"));
        assert_eq!(games[0].tag("WhiteElo"), Some("2210"));
        assert_eq!(games[0].moves, ["e4", "e5", "Nf3", "Nc6", "Bb5", "a6"]);
        assert_eq!(games[1].tag("Event"), Some("Rated Rapid game"));
        assert_eq!(games[1].moves, ["d4", "d5", "c4", "dxc4"]);
    }

    #[test]
    fn move_numbers_glued_to_moves() {
        let games: Vec<Game> = Reader::new("1.e4 e5 2.Nf3 1/2-1/2\n".as_bytes())
            .map(Result::unwrap)
            .collect();
        assert_eq!(games[0].moves, ["e4", "e5", "Nf3"]);
    }

    #[test]
    fn game_without_moves_and_zero_castling() {
        let pgn = "[Event \"A\"]\n\n1-0\n\n[Event \"B\"]\n\n1. e4 e5 2. 0-0 *\n";
        let games: Vec<Game> = Reader::new(pgn.as_bytes()).map(Result::unwrap).collect();
        assert_eq!(games.len(), 2);
        assert!(games[0].moves.is_empty());
        assert_eq!(games[1].tag("Event"), Some("B"));
        assert_eq!(games[1].moves, ["e4", "e5", "0-0"]);
    }

    #[test]
    fn escaped_quotes_in_tags() {
        assert_eq!(
            parse_tag(r#"[White "Ann \"The Rook\" Lee"]"#),
            Some(("White".into(), r#"Ann "The Rook" Lee"#.into()))
        );
    }
}
