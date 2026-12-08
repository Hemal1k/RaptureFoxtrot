//! SVG path data → absolute segments (M/L/H/V/C/S/A/Z, absolute and
//! relative), for the hand-drawn icons of 1.3 kept as their SVG strings.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    /// Control 1, control 2, end.
    Cubic(f32, f32, f32, f32, f32, f32),
    /// Radii, x-axis rotation (degrees), large arc, sweep (clockwise), end.
    Arc {
        rx: f32,
        ry: f32,
        rot: f32,
        large: bool,
        sweep: bool,
        x: f32,
        y: f32,
    },
    Close,
}

struct Lexer<'a> {
    s: &'a [u8],
    i: usize,
}

impl Lexer<'_> {
    fn skip(&mut self) {
        while self.i < self.s.len()
            && (self.s[self.i].is_ascii_whitespace() || self.s[self.i] == b',')
        {
            self.i += 1;
        }
    }
    fn command(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.s.get(self.i)?;
        if c.is_ascii_alphabetic() {
            self.i += 1;
            Some(c)
        } else {
            None
        }
    }
    fn at_number(&mut self) -> bool {
        self.skip();
        self.s
            .get(self.i)
            .is_some_and(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.'))
    }
    fn number(&mut self) -> Option<f32> {
        self.skip();
        let start = self.i;
        let mut seen_dot = false;
        let mut seen_exp = false;
        if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
            self.i += 1;
        }
        while let Some(&c) = self.s.get(self.i) {
            if c.is_ascii_digit() {
                self.i += 1;
            } else if c == b'.' && !seen_dot && !seen_exp {
                seen_dot = true;
                self.i += 1;
            } else if (c == b'e' || c == b'E') && !seen_exp {
                seen_exp = true;
                self.i += 1;
                if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
        std::str::from_utf8(&self.s[start..self.i])
            .ok()?
            .parse()
            .ok()
    }
    /// Arc flags may be written without separators ("0 1 1" or "011").
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.s.get(self.i)?;
        self.i += 1;
        match c {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    }
}

/// Parses path data; None on malformed input.
pub fn parse(d: &str) -> Option<Vec<Seg>> {
    let mut lx = Lexer {
        s: d.as_bytes(),
        i: 0,
    };
    let mut out = Vec::new();
    let (mut cx, mut cy) = (0.0f32, 0.0f32);
    let (mut sx, mut sy) = (0.0f32, 0.0f32);
    // last cubic's second control point, for S
    let mut last_c2: Option<(f32, f32)> = None;
    let mut cmd = lx.command()?;
    loop {
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (cx, cy) } else { (0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            b'M' => {
                let x = lx.number()? + ox;
                let y = lx.number()? + oy;
                out.push(Seg::Move(x, y));
                (cx, cy, sx, sy) = (x, y, x, y);
                last_c2 = None;
                // further pairs are implicit line-tos
                cmd = if rel { b'l' } else { b'L' };
                if !lx.at_number() {
                    match lx.command() {
                        Some(c) => cmd = c,
                        None => break,
                    }
                }
                continue;
            }
            b'L' => {
                let x = lx.number()? + ox;
                let y = lx.number()? + oy;
                out.push(Seg::Line(x, y));
                (cx, cy) = (x, y);
                last_c2 = None;
            }
            b'H' => {
                let x = lx.number()? + ox;
                out.push(Seg::Line(x, cy));
                cx = x;
                last_c2 = None;
            }
            b'V' => {
                let y = lx.number()? + oy;
                out.push(Seg::Line(cx, y));
                cy = y;
                last_c2 = None;
            }
            b'C' => {
                let (x1, y1) = (lx.number()? + ox, lx.number()? + oy);
                let (x2, y2) = (lx.number()? + ox, lx.number()? + oy);
                let (x, y) = (lx.number()? + ox, lx.number()? + oy);
                out.push(Seg::Cubic(x1, y1, x2, y2, x, y));
                last_c2 = Some((x2, y2));
                (cx, cy) = (x, y);
            }
            b'S' => {
                let (x1, y1) = match last_c2 {
                    Some((px, py)) => (2.0 * cx - px, 2.0 * cy - py),
                    None => (cx, cy),
                };
                let (x2, y2) = (lx.number()? + ox, lx.number()? + oy);
                let (x, y) = (lx.number()? + ox, lx.number()? + oy);
                out.push(Seg::Cubic(x1, y1, x2, y2, x, y));
                last_c2 = Some((x2, y2));
                (cx, cy) = (x, y);
            }
            b'A' => {
                let rx = lx.number()?;
                let ry = lx.number()?;
                let rot = lx.number()?;
                let large = lx.flag()?;
                let sweep = lx.flag()?;
                let (x, y) = (lx.number()? + ox, lx.number()? + oy);
                out.push(Seg::Arc {
                    rx,
                    ry,
                    rot,
                    large,
                    sweep,
                    x,
                    y,
                });
                (cx, cy) = (x, y);
                last_c2 = None;
            }
            b'Z' => {
                out.push(Seg::Close);
                (cx, cy) = (sx, sy);
                last_c2 = None;
                match lx.command() {
                    Some(c) => {
                        cmd = c;
                        continue;
                    }
                    None => break,
                }
            }
            _ => return None,
        }
        // the same command repeats while numbers follow
        if !lx.at_number() {
            match lx.command() {
                Some(c) => cmd = c,
                None => break,
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_lines_and_implicit_repeats() {
        let p = parse("M12 2.5v3M5 5.5l2 2").unwrap();
        assert_eq!(
            p,
            vec![
                Seg::Move(12.0, 2.5),
                Seg::Line(12.0, 5.5),
                Seg::Move(5.0, 5.5),
                Seg::Line(7.0, 7.5)
            ]
        );
        let q = parse("M9 3l1.6 4.4L15 9l-4.4 1.6z").unwrap();
        assert_eq!(q.len(), 5);
        assert_eq!(q[1], Seg::Line(10.6, 7.4));
        assert_eq!(q.last(), Some(&Seg::Close));
    }

    #[test]
    fn smooth_cubic_and_arc() {
        let p = parse("M2 17c4 0 5-11 10-11s6 11 10 11").unwrap();
        assert_eq!(p[1], Seg::Cubic(6.0, 17.0, 7.0, 6.0, 12.0, 6.0));
        // reflected control point: (12,6) - ((7,6) - (12,6)) = (17,6)
        assert_eq!(p[2], Seg::Cubic(17.0, 6.0, 18.0, 17.0, 22.0, 17.0));
        let a = parse("M19.5 12a7.5 7.5 0 1 1-2.2-5.3").unwrap();
        match a[1] {
            Seg::Arc {
                large, sweep, x, y, ..
            } => {
                assert!(large && sweep);
                assert!((x - 17.3).abs() < 1e-4 && (y - 6.7).abs() < 1e-4);
            }
            other => panic!("not an arc: {other:?}"),
        }
        assert!(parse("M0 0 X").is_none());
    }
}
