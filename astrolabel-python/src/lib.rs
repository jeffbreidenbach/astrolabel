//! Python bindings: the native half of the `astrolabel_chart` package. The
//! Python half (`python/astrolabel_chart`) checks and shapes the arguments;
//! these functions take contiguous arrays only.

#![forbid(unsafe_code)]
// The core's DecodeError carries a whole Fix; it is returned once per call.
#![allow(clippy::result_large_err)]

use astrolabel_core::chart::{decode_chart_tracked, decode_photo, encode_chart_cmyk_sized, PRINT_CELL, SYMBOLOGY_VERSION, TILT_DEG};
use astrolabel_core::codes::CodeSet;
use astrolabel_core::decode::{DecodeError, DecodeParams, Fix as CoreFix, Image};
use astrolabel_core::payload::{Content, Payload, Reader};
use astrolabel_core::region::{lattice_residuals, locate_cells, LocatedCell, Pixels};
use numpy::{PyArray1, PyArray2, PyArrayMethods, PyReadonlyArray1, PyReadonlyArray2, PyUntypedArrayMethods};
use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyString};
use std::sync::OnceLock;

create_exception!(_astrolabel, NoFixError, PyException, "No chart was found at the image center.");
create_exception!(_astrolabel, LowConfidenceError, NoFixError, "A chart was found but its address is uncertain; `.fix` holds the guess.");

/// The most px a chart may have, as the command's.
const MAX_PX: usize = 2_000_000_000;

fn codes() -> &'static CodeSet {
    static CODES: OnceLock<CodeSet> = OnceLock::new();
    CODES.get_or_init(CodeSet::chart)
}

/// Where a chart is: the cell at the image center and the map from chart
/// cells to image pixels.
#[pyclass(frozen, module = "astrolabel_chart")]
#[derive(Clone)]
struct Fix {
    /// Chart cell at the image center, x (cell centers are integers).
    #[pyo3(get)]
    x: f64,
    /// Chart cell at the image center, y.
    #[pyo3(get)]
    y: f64,
    /// Direction of the chart's +x axis in the image, radians (image y down).
    #[pyo3(get)]
    angle: f64,
    /// Cell pitch in image pixels.
    #[pyo3(get)]
    cell_px: f64,
    /// Decision margin as a z-score (bigger is better).
    #[pyo3(get)]
    confidence: f64,
    /// Best alignment score in noise units.
    #[pyo3(get)]
    strength: f64,
    /// Number of cells read.
    #[pyo3(get)]
    cells: usize,
    /// The chart carries a payload (see `PayloadReader`).
    #[pyo3(get)]
    data_cells: bool,
    core: CoreFix,
}

#[pymethods]
impl Fix {
    /// Homography from chart cells to image pixels, 3 × 3:
    /// [x y w]ᵀ = H [X Y 1]ᵀ, with pixel (x, y) centered at (x, y) (numpy's
    /// `img[y, x]`).
    #[getter]
    fn homography<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyArray2<f64>>> {
        PyArray1::from_slice(py, &self.core.h).reshape([3, 3])
    }

    fn __repr__(&self) -> String {
        format!(
            "Fix(x={:.3}, y={:.3}, angle={:.4}, cell_px={:.3}, confidence={:.2}, strength={:.2}, cells={})",
            self.x, self.y, self.angle, self.cell_px, self.confidence, self.strength, self.cells
        )
    }
}

impl From<CoreFix> for Fix {
    fn from(f: CoreFix) -> Self {
        Fix {
            x: f.x,
            y: f.y,
            angle: f.angle,
            cell_px: f.cell_px,
            confidence: f.confidence,
            strength: f.strength,
            cells: f.cells,
            data_cells: f.data_cells,
            core: f,
        }
    }
}

fn decode_err(py: Python<'_>, e: DecodeError) -> PyErr {
    match e {
        DecodeError::TooSmall => NoFixError::new_err("image too small (need at least 32 × 32 px)"),
        DecodeError::NoLattice => NoFixError::new_err("no chart hatching found at the image center"),
        DecodeError::TooFewCells { cols, rows, need } => NoFixError::new_err(format!("too few cells read ({cols} × {rows}, need {need})")),
        DecodeError::LowConfidence(f) => {
            let err =
                LowConfidenceError::new_err(format!("low confidence: confidence {:.2}, strength {:.2} at ({:.2}, {:.2})", f.confidence, f.strength, f.x, f.y));
            if let Ok(fix) = Py::new(py, Fix::from(f)) {
                let _ = err.value(py).setattr("fix", fix);
            }
            err
        }
    }
}

/// Encodes a chart: four planes (C, M, Y, K), height × width, 1 where that
/// toner prints. `coverage` is (4,) or (height, width, 4) float32. At most
/// one of `url`, `text` and `data`: the payload.
#[pyfunction]
#[pyo3(signature = (width, height, origin, coverage, turn, cell_px, url = None, text = None, data = None))]
#[allow(clippy::too_many_arguments)]
fn encode<'py>(
    py: Python<'py>,
    width: usize,
    height: usize,
    origin: (i64, i64),
    coverage: PyReadonlyArray1<'py, f32>,
    turn: f64,
    cell_px: f64,
    url: Option<String>,
    text: Option<String>,
    data: Option<Vec<u8>>,
) -> PyResult<[Bound<'py, PyArray2<u8>>; 4]> {
    // (Not `<`, which NaN would pass.)
    if !(cell_px >= 1.0 && cell_px.is_finite()) {
        return Err(PyValueError::new_err("cell_px must be at least 1"));
    }
    if !turn.is_finite() {
        return Err(PyValueError::new_err("turn must be finite"));
    }
    let cov = coverage.as_slice()?;
    let n = width.checked_mul(height).filter(|&n| n <= MAX_PX).ok_or_else(|| PyValueError::new_err("chart too large"))?;
    // The same cells, whatever multiple of the period the origin is off by.
    let origin = (origin.0.rem_euclid(codes().period_x() as i64), origin.1.rem_euclid(codes().period_y() as i64));
    if cov.len() != 4 && cov.len() != 4 * n {
        return Err(PyValueError::new_err("coverage must hold 4 values or 4 per pixel"));
    }
    let content = match (url, text, data) {
        (None, None, None) => None,
        (Some(url), None, None) => Some(Content::Url(url)),
        (None, Some(text), None) => Some(Content::Text(text)),
        (None, None, Some(data)) => Some(Content::Binary(data)),
        _ => return Err(PyValueError::new_err("give one of url, text and data")),
    };
    let with_payload;
    let codes = match content {
        None => codes(),
        Some(content) => {
            let p = Payload::new(&content).map_err(PyValueError::new_err)?;
            let cells = (width as f64 / cell_px * (height as f64 / cell_px)) as usize;
            if p.cells() > cells {
                return Err(PyValueError::new_err(format!("the payload needs {} cells, the chart has {cells}", p.cells())));
            }
            with_payload = codes().clone().with_payload(p);
            &with_payload
        }
    };
    let planes = py.detach(|| {
        if cov.len() == 4 {
            let c = [cov[0], cov[1], cov[2], cov[3]];
            encode_chart_cmyk_sized(width, height, origin, turn, cell_px, codes, &|_, _| c)
        } else {
            encode_chart_cmyk_sized(width, height, origin, turn, cell_px, codes, &|x, y| {
                let i = 4 * (y * width + x);
                [cov[i], cov[i + 1], cov[i + 2], cov[i + 3]]
            })
        }
    });
    let [c, m, y, k] = planes;
    let arr = |v: Vec<u8>| PyArray1::from_vec(py, v).reshape([height, width]);
    Ok([arr(c)?, arr(m)?, arr(y)?, arr(k)?])
}

/// Darkness image from contiguous (H, W, 3) RGB or (H, W) gray bytes.
fn image(shape: &[usize], px: &[u8]) -> PyResult<Image> {
    let need = shape.iter().try_fold(1usize, |a, &d| a.checked_mul(d));
    if need != Some(px.len()) {
        return Err(PyValueError::new_err(format!(
            "image has {} bytes, but shape {shape:?} needs {}",
            px.len(),
            need.map_or("more".to_string(), |n| n.to_string())
        )));
    }
    match *shape {
        [h, w, 3] => Ok(Image::darkness_from_rgb8(w, h, px)),
        [h, w] => Ok(Image::darkness_from_luma8(w, h, w, px)),
        _ => Err(PyValueError::new_err("image must be (H, W, 3) RGB or (H, W) gray")),
    }
}

/// Decodes the chart at the image center. `prior` (9 values, chart cells to
/// image pixels) decodes faster near a previous fix, within `radius` cells.
#[pyfunction]
#[pyo3(signature = (image_bytes, shape, prior = None, radius = 12))]
fn decode(py: Python<'_>, image_bytes: PyReadonlyArray1<'_, u8>, shape: Vec<usize>, prior: Option<PyReadonlyArray1<'_, f64>>, radius: i64) -> PyResult<Fix> {
    let img = image(&shape, image_bytes.as_slice()?)?;
    let prior: Option<[f64; 9]> = match prior {
        Some(p) => Some(p.as_slice()?.try_into().map_err(|_| PyValueError::new_err("prior must be 3 × 3"))?),
        None => None,
    };
    let res = py.detach(|| {
        let params = DecodeParams::default();
        match prior {
            Some(h) => decode_chart_tracked(&img, codes(), &params, &h, radius.max(1)),
            None => decode_photo(&img, codes(), &params),
        }
    });
    res.map(Fix::from).map_err(|e| decode_err(py, e))
}

type Located<'py> = (Fix, Bound<'py, PyArray2<i64>>, Bound<'py, PyArray2<f64>>);

/// Every chart cell the image shows: the fix, then (N, 2) chart cells (i, j)
/// and (N, 2) image positions (x, y) of their centers.
#[pyfunction]
fn locate<'py>(py: Python<'py>, image_bytes: PyReadonlyArray1<'py, u8>, shape: Vec<usize>) -> PyResult<Located<'py>> {
    let px = image_bytes.as_slice()?;
    let res = match *shape {
        [h, w, 3] => py.detach(|| locate_cells(w, h, Pixels::Rgb(px), codes())),
        [h, w] => py.detach(|| locate_cells(w, h, Pixels::Gray(px), codes())),
        _ => return Err(PyValueError::new_err("image must be (H, W, 3) RGB or (H, W) gray")),
    };
    let (fix, cells) = res.map_err(|e| decode_err(py, e))?;
    let ij: Vec<i64> = cells.iter().flat_map(|c| [c.i, c.j]).collect();
    let xy: Vec<f64> = cells.iter().flat_map(|c| [c.x, c.y]).collect();
    let n = cells.len();
    Ok((fix.into(), PyArray1::from_vec(py, ij).reshape([n, 2])?, PyArray1::from_vec(py, xy).reshape([n, 2])?))
}

/// Each cell's offset (image px) from the projective lattice that best fits
/// them all: (N, 2). NaN if fewer than 8 cells.
#[pyfunction]
fn residuals<'py>(py: Python<'py>, ij: PyReadonlyArray2<'py, i64>, xy: PyReadonlyArray2<'py, f64>) -> PyResult<Bound<'py, PyArray2<f64>>> {
    if ij.shape() != xy.shape() || ij.shape()[1] != 2 {
        return Err(PyValueError::new_err("ij and xy must both be (N, 2)"));
    }
    let (ij, xy) = (ij.as_slice()?, xy.as_slice()?);
    let cells: Vec<LocatedCell> = ij.chunks(2).zip(xy.chunks(2)).map(|(a, b)| LocatedCell { i: a[0], j: a[1], x: b[0], y: b[1] }).collect();
    let r: Vec<f64> = py.detach(|| lattice_residuals(&cells)).into_iter().flat_map(|(dx, dy)| [dx, dy]).collect();
    PyArray1::from_vec(py, r).reshape([cells.len(), 2])
}

/// Gathers a chart's payload over any number of images.
#[pyclass(module = "astrolabel_chart")]
#[derive(Default)]
struct RawReader(Reader);

/// A payload read: its kind ("url", "text" or "data"), the content, how
/// likely it is wrong, and its length in bits.
type RawPayload = (&'static str, Py<PyAny>, f64, usize);

#[pymethods]
impl RawReader {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    fn add(&mut self, py: Python<'_>, image_bytes: PyReadonlyArray1<'_, u8>, shape: Vec<usize>, fix: &Fix) -> PyResult<usize> {
        let px = image_bytes.as_slice()?;
        let (w, h, pixels) = match *shape {
            [h, w, 3] => (w, h, Pixels::Rgb(px)),
            [h, w] => (w, h, Pixels::Gray(px)),
            _ => return Err(PyValueError::new_err("image must be (H, W, 3) RGB or (H, W) gray")),
        };
        if w == 0 || h == 0 {
            return Err(PyValueError::new_err("the image is empty"));
        }
        let reader = &mut self.0;
        Ok(py.detach(|| reader.add_image(w, h, pixels, &fix.core, codes())))
    }

    fn decode(&self, py: Python<'_>) -> PyResult<Option<RawPayload>> {
        let reader = &self.0;
        let Some(d) = py.detach(|| reader.decode()) else { return Ok(None) };
        let (kind, content) = match d.content {
            Content::Url(s) => ("url", PyString::new(py, &s).into_any()),
            Content::Text(s) => ("text", PyString::new(py, &s).into_any()),
            Content::Binary(b) => ("data", PyBytes::new(py, &b).into_any()),
        };
        Ok(Some((kind, content.unbind(), d.p_wrong, d.bits)))
    }

    fn clear(&mut self) {
        self.0.clear();
    }

    #[getter]
    fn cells(&self) -> usize {
        self.0.cells()
    }
}

/// Runs the `astrolabel` command on `args` (without the program name);
/// returns the exit status.
#[pyfunction]
fn run_cli(py: Python<'_>, args: Vec<String>) -> u8 {
    py.detach(|| astrolabel_cli::run(&args))
}

#[pymodule]
fn _astrolabel(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("SYMBOLOGY_VERSION", SYMBOLOGY_VERSION)?;
    m.add("TILT_DEG", TILT_DEG)?;
    m.add("PRINT_CELL", PRINT_CELL)?;
    m.add("NoFixError", py.get_type::<NoFixError>())?;
    m.add("LowConfidenceError", py.get_type::<LowConfidenceError>())?;
    m.add_class::<Fix>()?;
    m.add_class::<RawReader>()?;
    m.add_function(wrap_pyfunction!(encode, m)?)?;
    m.add_function(wrap_pyfunction!(decode, m)?)?;
    m.add_function(wrap_pyfunction!(locate, m)?)?;
    m.add_function(wrap_pyfunction!(residuals, m)?)?;
    m.add_function(wrap_pyfunction!(run_cli, m)?)?;
    Ok(())
}
