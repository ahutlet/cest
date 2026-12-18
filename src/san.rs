use cozy_chess::{Board, File, Move, Piece, Rank, Square};

/// Finds the legal move a SAN string names, or `None` if it names no legal
/// move or more than one. Castling comes back in cozy-chess's king-takes-rook
/// form, ready for `Board::play`.
pub fn parse_san(board: &Board, san: &str) -> Option<Move> {
    let san = san.trim_end_matches(['+', '#', '!', '?']);
    let color = board.side_to_move();
    let castle = match san {
        "O-O" | "0-0" => Some(board.castle_rights(color).short),
        "O-O-O" | "0-0-0" => Some(board.castle_rights(color).long),
        _ => None,
    };
    if let Some(rook_file) = castle {
        let to = Square::new(rook_file?, Rank::First.relative_to(color));
        let mv = Move {
            from: board.king(color),
            to,
            promotion: None,
        };
        return board.is_legal(mv).then_some(mv);
    }

    let (body, promotion) = match san.split_once('=') {
        Some((body, p)) => (body, Some(piece_from_letter(p.chars().next()?)?)),
        None => (san, None),
    };
    let mut chars: Vec<char> = body.chars().filter(|&c| c != 'x').collect();
    let piece = match chars.first().copied().and_then(piece_from_letter) {
        Some(piece) => {
            chars.remove(0);
            piece
        }
        None => Piece::Pawn,
    };
    if chars.len() < 2 || chars.len() > 4 {
        return None;
    }
    let (hint, dest) = chars.split_at(chars.len() - 2);
    let to = Square::new(File::try_from(dest[0]).ok()?, Rank::try_from(dest[1]).ok()?);
    let mut from_file = None;
    let mut from_rank = None;
    for &c in hint {
        match (File::try_from(c), Rank::try_from(c)) {
            (Ok(f), _) => from_file = Some(f),
            (_, Ok(r)) => from_rank = Some(r),
            _ => return None,
        }
    }

    let mut found = None;
    let mut count = 0;
    board.generate_moves(|moves| {
        if moves.piece == piece {
            for mv in moves {
                let castling = piece == Piece::King && board.color_on(mv.to) == Some(color);
                if mv.to == to
                    && mv.promotion == promotion
                    && !castling
                    && from_file.is_none_or(|f| mv.from.file() == f)
                    && from_rank.is_none_or(|r| mv.from.rank() == r)
                {
                    found = Some(mv);
                    count += 1;
                }
            }
        }
        false
    });
    if count == 1 { found } else { None }
}

fn piece_from_letter(c: char) -> Option<Piece> {
    match c {
        'N' => Some(Piece::Knight),
        'B' => Some(Piece::Bishop),
        'R' => Some(Piece::Rook),
        'Q' => Some(Piece::Queen),
        'K' => Some(Piece::King),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(fen: &str, sans: &[&str]) -> Board {
        let mut board: Board = fen.parse().unwrap();
        for san in sans {
            let mv = parse_san(&board, san).unwrap_or_else(|| panic!("{san} in {board}"));
            board.play(mv);
        }
        board
    }

    const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

    #[test]
    fn opening_with_castling_and_captures() {
        let board = play(
            START,
            &[
                "e4", "e5", "Nf3", "Nc6", "Bb5", "a6", "Bxc6", "dxc6", "O-O", "Bg4",
            ],
        );
        assert_eq!(
            board.to_string(),
            "r2qkbnr/1pp2ppp/p1p5/4p3/4P1b1/5N2/PPPP1PPP/RNBQ1RK1 w kq - 2 6"
        );
    }

    #[test]
    fn disambiguation_promotion_and_long_castling() {
        let board: Board = "r3k2r/1P6/8/8/8/8/8/R3K2R w KQkq - 0 1".parse().unwrap();
        assert!(
            parse_san(&board, "R1d1").is_some(),
            "a needless hint still names one move"
        );
        assert!(
            parse_san(&board, "Rd1").is_some(),
            "only the a1 rook reaches d1"
        );
        assert!(parse_san(&board, "Rb1").is_some());
        assert!(
            parse_san(&board, "Rf1").is_some(),
            "only the h1 rook reaches f1"
        );
        assert!(parse_san(&board, "bxa8=Q+").is_some());
        assert!(parse_san(&board, "b8=N").is_some());
        assert!(
            parse_san(&board, "b8").is_none(),
            "a promotion needs a piece"
        );
        assert!(parse_san(&board, "O-O-O").is_some());
        let two_rooks: Board = "4k3/8/8/8/8/8/8/R3K2R w - - 0 1".parse().unwrap();
        assert!(parse_san(&two_rooks, "Rf1").is_some());
        let both: Board = "4k3/8/8/8/8/8/8/R4RK1 w - - 0 1".parse().unwrap();
        assert!(parse_san(&both, "Rd1").is_none(), "ambiguous");
        assert!(parse_san(&both, "Rad1").is_some());
        assert!(parse_san(&both, "Rfd1").is_some());
    }

    #[test]
    fn en_passant_and_bad_input() {
        let board = play(START, &["e4", "a6", "e5", "d5", "exd6"]);
        assert_eq!(
            board.to_string(),
            "rnbqkbnr/1pp1pppp/p2P4/8/8/8/PPPP1PPP/RNBQKBNR b KQkq - 0 3"
        );
        let start: Board = START.parse().unwrap();
        for bad in ["e5", "Ke2", "O-O", "Nf4", "z9", "", "Qxx"] {
            assert!(parse_san(&start, bad).is_none(), "{bad}");
        }
    }
}
