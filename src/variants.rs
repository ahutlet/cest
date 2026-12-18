//! Small edits to a position, for comparing how engines' evaluations react.

use cozy_chess::{Board, BoardBuilder, Color, Piece, Square};

/// The position mirrored left to right. `None` with castling rights or an
/// en passant square, which a mirror would make meaningless.
pub fn mirror(board: &Board) -> Option<Board> {
    if has_rights(board) || board.en_passant().is_some() {
        return None;
    }
    let from = BoardBuilder::from_board(board);
    let mut to = from.clone();
    for sq in Square::ALL {
        to.board[sq.flip_file() as usize] = from.board[sq as usize];
    }
    to.build().ok()
}

/// The same position with the colours swapped and the board turned over,
/// so the side to move is the other colour in the same situation.
pub fn flip(board: &Board) -> Option<Board> {
    if board.en_passant().is_some() {
        return None;
    }
    let from = BoardBuilder::from_board(board);
    let mut to = from.clone();
    for sq in Square::ALL {
        to.board[sq.flip_rank() as usize] = from.board[sq as usize].map(|(p, c)| (p, !c));
    }
    to.side_to_move = !from.side_to_move;
    to.castle_rights = [from.castle_rights[1], from.castle_rights[0]];
    to.build().ok()
}

/// Every position reached by moving one piece (not a king or pawn) to an
/// empty neighbouring square, or by removing one pawn, that is legal and
/// leaves the side to move out of check. Each comes with a short label.
pub fn edits(board: &Board) -> Vec<(String, Board)> {
    let from = BoardBuilder::from_board(board);
    let mut out = Vec::new();
    let mut keep = |label: String, b: BoardBuilder| {
        if let Ok(edited) = b.build()
            && edited.checkers().is_empty()
        {
            out.push((label, edited));
        }
    };
    for sq in Square::ALL {
        let Some((piece, color)) = from.board[sq as usize] else {
            continue;
        };
        match piece {
            Piece::King => {}
            Piece::Pawn => {
                let mut b = from.clone();
                b.board[sq as usize] = None;
                keep(format!("remove {} pawn {sq}", colour_name(color)), b);
            }
            _ => {
                for to in neighbours(sq) {
                    if from.board[to as usize].is_none() {
                        let mut b = from.clone();
                        b.board[to as usize] = b.board[sq as usize].take();
                        keep(
                            format!("shift {} {piece:?} {sq} {to}", colour_name(color)),
                            b,
                        );
                    }
                }
            }
        }
    }
    out
}

fn neighbours(sq: Square) -> impl Iterator<Item = Square> {
    let (f, r) = (sq.file() as i32, sq.rank() as i32);
    (-1..=1)
        .flat_map(move |df| (-1..=1).map(move |dr| (f + df, r + dr)))
        .filter(move |&(nf, nr)| (nf, nr) != (f, r) && (0..8).contains(&nf) && (0..8).contains(&nr))
        .map(|(nf, nr)| Square::index(nr as usize * 8 + nf as usize))
}

fn has_rights(board: &Board) -> bool {
    Color::ALL.iter().any(|&c| {
        let rights = board.castle_rights(c);
        rights.short.is_some() || rights.long.is_some()
    })
}

fn colour_name(c: Color) -> &'static str {
    match c {
        Color::White => "white",
        Color::Black => "black",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(fen: &str) -> Board {
        fen.parse().unwrap()
    }

    #[test]
    fn mirror_and_flip() {
        let b = board("6k1/5ppp/8/8/8/8/1Q3PPP/6K1 w - - 0 1");
        assert_eq!(
            mirror(&b).unwrap().to_string(),
            "1k6/ppp5/8/8/8/8/PPP3Q1/1K6 w - - 0 1"
        );
        assert_eq!(
            flip(&b).unwrap().to_string(),
            "6k1/1q3ppp/8/8/8/8/5PPP/6K1 b - - 0 1"
        );
        assert_eq!(flip(&flip(&b).unwrap()).unwrap(), b);
        let castling = board("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1");
        assert!(mirror(&castling).is_none());
        assert_eq!(
            flip(&castling).unwrap().to_string(),
            "r3k2r/8/8/8/8/8/8/R3K2R b KQkq - 0 1"
        );
    }

    #[test]
    fn edits_are_legal_and_quiet() {
        let b = board("6k1/5ppp/8/8/8/8/1Q3PPP/6K1 w - - 0 1");
        let edits = edits(&b);
        // Six pawns can go; the queen has eight empty neighbours.
        assert_eq!(
            edits
                .iter()
                .filter(|(l, _)| l.starts_with("remove"))
                .count(),
            6
        );
        assert_eq!(
            edits.iter().filter(|(l, _)| l.starts_with("shift")).count(),
            8
        );
        assert!(edits.iter().any(|(l, _)| l == "shift white Queen b2 c3"));
        for (_, e) in &edits {
            assert!(e.checkers().is_empty());
        }
    }
}
