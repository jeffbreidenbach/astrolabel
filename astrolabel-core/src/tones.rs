//! Tone curves as the library takes them: a printer's, at one or more cell
//! sizes, read from the file `astrolabel calibrate` writes.

use crate::api::EncodeError;
use crate::chart::{Tones, PRINT_CELL};

/// How a printer's hatching looks, so pictures print in their right tones:
/// for each toner, the plain tone each hatch coverage looks like.
///
/// The default is a color laser printer, a Brother HL-3170CDW, which suits
/// others roughly. To measure yours, print and photograph the sheet that the
/// `astrolabel calibrate` command makes; it writes a file for
/// [`ToneCurves::from_json`].
#[derive(Clone, Debug, PartialEq)]
pub struct ToneCurves {
    turn: Option<f64>,
    /// Curves per cell size (mm), the first the default for charts made with
    /// them. None: linear.
    sizes: Vec<(f64, Tones)>,
}

impl Default for ToneCurves {
    fn default() -> Self {
        ToneCurves { turn: None, sizes: [PRINT_CELL, PRINT_CELL / 2].map(|px| px as f64 * 25.4 / 600.0).map(|mm| (mm, Tones::brother(mm))).to_vec() }
    }
}

impl ToneCurves {
    /// No correction: the coverage is the tone.
    pub fn linear() -> Self {
        ToneCurves { turn: None, sizes: vec![] }
    }

    /// Curves from the text of a file that `astrolabel calibrate --tones`
    /// wrote.
    pub fn from_json(text: &str) -> Result<Self, EncodeError> {
        // Its curves are at the top level, at its "cell mm" (default 1.355),
        // or per cell size, a list of objects each with its "cell mm" and
        // curves under "sizes".
        let mut j = Json { s: text.as_bytes(), i: 0, depth: 0 };
        let Value::Obj(fields) = j.value().ok_or_else(|| bad("not JSON"))? else { return Err(bad("not a JSON object")) };
        let num = |fields: &[(String, Value)], name: &str| {
            fields.iter().find_map(|(k, v)| match v {
                Value::Num(t) if k == name => Some(*t),
                _ => None,
            })
        };
        let sizes = match fields.iter().find(|(k, _)| k == "sizes") {
            Some((_, Value::Arr(list))) if !list.is_empty() => list
                .iter()
                .map(|v| match v {
                    Value::Obj(f) => Ok((num(f, "cell mm").ok_or_else(|| bad("each of \"sizes\" wants a \"cell mm\""))?, parse_tones(f)?)),
                    _ => Err(bad("\"sizes\" is a list of objects")),
                })
                .collect::<Result<Vec<_>, EncodeError>>()?,
            Some(_) => return Err(bad("\"sizes\" is a list of objects")),
            None => vec![(num(&fields, "cell mm").unwrap_or(1.355), parse_tones(&fields)?)],
        };
        Ok(ToneCurves { turn: num(&fields, "turn"), sizes })
    }

    /// The turn (degrees) they were measured at, if known: they hold only
    /// there.
    #[doc(hidden)]
    pub fn turn(&self) -> Option<f64> {
        self.turn
    }

    /// The cell size charts made with them default to.
    #[doc(hidden)]
    pub fn cell_mm(&self) -> f64 {
        self.sizes.first().map_or(PRINT_CELL as f64 * 25.4 / 600.0, |s| s.0)
    }

    /// The curves for cells of `cell_mm` (see [`Tones::for_cell`]); None if
    /// linear.
    #[doc(hidden)]
    pub fn at(&self, cell_mm: f64) -> Option<Tones> {
        (!self.sizes.is_empty()).then(|| Tones::for_cell(&self.sizes, cell_mm))
    }
}

fn bad(what: &str) -> EncodeError {
    EncodeError::Tones(what.into())
}

/// One cell size's curves: "c", "m", "y", "k", and any toner inside
/// another's ("m in y" and the like).
fn parse_tones(fields: &[(String, Value)]) -> Result<Tones, EncodeError> {
    let curve = |name: &str| -> Result<Vec<[f32; 2]>, EncodeError> {
        let Some((_, Value::Arr(pts))) = fields.iter().find(|(k, _)| k == name) else { return Err(bad(&format!("no \"{name}\" curve"))) };
        let mut c = Vec::new();
        for p in pts {
            match p {
                Value::Arr(xy) => match xy[..] {
                    [Value::Num(a), Value::Num(b)] => c.push([a as f32, b as f32]),
                    _ => return Err(bad(&format!("\"{name}\": points are [coverage, looks like]"))),
                },
                _ => return Err(bad(&format!("\"{name}\": points are [coverage, looks like]"))),
            }
        }
        let ok = c.first() == Some(&[0.0, 0.0]) && c.last() == Some(&[100.0, 100.0]) && c.windows(2).all(|w| w[1][0] > w[0][0] && w[1][1] >= w[0][1]);
        if !ok {
            return Err(bad(&format!("\"{name}\" must rise from [0, 0] to [100, 100]")));
        }
        Ok(c)
    };
    let mut nested = Vec::new();
    let toner = |c: u8| ["c", "m", "y"].iter().position(|&t| t.as_bytes()[0] == c);
    for (k, _) in fields {
        if let &[i, b' ', b'i', b'n', b' ', o] = k.as_bytes() {
            if let (Some(i), Some(o)) = (toner(i), toner(o)) {
                if i != o {
                    nested.push((i, o, curve(k)?));
                }
            }
        }
    }
    let solids = match fields.iter().find(|(k, _)| k == "solids") {
        None => None,
        Some((_, Value::Arr(v))) => {
            let n: Vec<f32> = v.iter().filter_map(|v| if let Value::Num(n) = v { Some(*n as f32) } else { None }).collect();
            match n.as_chunks::<3>() {
                (&[c, m, y, k], []) if n.iter().all(|v| (0.0..=1.0).contains(v)) => Some([c, m, y, k]),
                _ => return Err(bad(SOLIDS)),
            }
        }
        Some(_) => return Err(bad(SOLIDS)),
    };
    Ok(Tones { curves: [curve("c")?, curve("m")?, curve("y")?, curve("k")?], nested, solids })
}

const SOLIDS: &str = "\"solids\" is 12 numbers from 0 to 1: the red, green and blue of solid c, m, y and k";

/// Just enough JSON for a tone profile.
enum Value {
    Num(f64),
    Arr(Vec<Value>),
    Obj(Vec<(String, Value)>),
    Other,
}

struct Json<'a> {
    s: &'a [u8],
    i: usize,
    /// How deep in lists and objects.
    depth: usize,
}

impl Json<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        let ok = self.s.get(self.i) == Some(&c);
        self.i += ok as usize;
        ok
    }

    fn string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let mut out = Vec::new();
        loop {
            match *self.s.get(self.i)? {
                b'"' => break,
                b'\\' => {
                    self.i += 1;
                    out.push(match *self.s.get(self.i)? {
                        b'n' => b'\n',
                        b't' => b'\t',
                        c => c,
                    });
                }
                c => out.push(c),
            }
            self.i += 1;
        }
        self.i += 1;
        String::from_utf8(out).ok()
    }

    /// The next value; none past 16 deep, far more than a profile nests.
    fn value(&mut self) -> Option<Value> {
        self.depth += 1;
        let v = if self.depth <= 16 { self.any() } else { None };
        self.depth -= 1;
        v
    }

    fn any(&mut self) -> Option<Value> {
        self.ws();
        match *self.s.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut f = Vec::new();
                if !self.eat(b'}') {
                    loop {
                        let k = self.string()?;
                        if !self.eat(b':') {
                            return None;
                        }
                        f.push((k, self.value()?));
                        if self.eat(b'}') {
                            break;
                        }
                        if !self.eat(b',') {
                            return None;
                        }
                    }
                }
                Some(Value::Obj(f))
            }
            b'[' => {
                self.i += 1;
                let mut a = Vec::new();
                if !self.eat(b']') {
                    loop {
                        a.push(self.value()?);
                        if self.eat(b']') {
                            break;
                        }
                        if !self.eat(b',') {
                            return None;
                        }
                    }
                }
                Some(Value::Arr(a))
            }
            b'"' => self.string().map(|_| Value::Other),
            _ => {
                let start = self.i;
                while self.s.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || b"+-.".contains(c)) {
                    self.i += 1;
                }
                let w = std::str::from_utf8(&self.s[start..self.i]).ok()?;
                match w {
                    "true" | "false" | "null" => Some(Value::Other),
                    _ => w.parse().ok().map(Value::Num),
                }
            }
        }
    }
}
