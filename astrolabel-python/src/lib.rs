//! Python bindings: the native half of the `astrolabel_chart` package. The
//! Python half (`python/astrolabel_chart`) checks and shapes the arguments;
//! these functions take contiguous arrays only.

#![forbid(unsafe_code)]
// The core's DecodeError carries a whole Fix; it is returned once per call.
#![allow(clippy::result_large_err)]

use astrolabel_core::{Cell, Chart, DecodeError, Fix as CoreFix, Image, Payload, PayloadReader as CoreReader, ToneCurves as CoreTones};
use numpy::{PyArray1, PyArray2, PyArray3, PyArrayMethods, PyReadonlyArray1, PyReadonlyArray2, PyUntypedArrayMethods};
use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyString};

create_exception!(_astrolabel, NoFixError, PyException, "No chart was found at the image center.");
create_exception!(_astrolabel, LowConfidenceError, NoFixError, "A chart was found but its address is uncertain; `.fix` holds the guess.");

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
    has_payload: bool,
    core: CoreFix,
}

#[pymethods]
impl Fix {
    /// Homography from chart cells to image pixels, 3 × 3:
    /// [x y w]ᵀ = H [X Y 1]ᵀ, with pixel (x, y) centered at (x, y) (numpy's
    /// `img[y, x]`).
    #[getter]
    fn homography<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyArray2<f64>>> {
        PyArray1::from_slice(py, &self.core.homography).reshape([3, 3])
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
            has_payload: f.has_payload,
            core: f,
        }
    }
}

fn decode_err(py: Python<'_>, e: DecodeError) -> PyErr {
    let words = e.to_string();
    let DecodeError::LowConfidence(f) = e else { return NoFixError::new_err(words) };
    let err = LowConfidenceError::new_err(words);
    if let Ok(fix) = Py::new(py, Fix::from(f)) {
        let _ = err.value(py).setattr("fix", fix);
    }
    err
}

/// An image over contiguous (H, W, 3) RGB or (H, W) gray bytes.
fn image<'a>(shape: &[usize], px: &'a [u8]) -> PyResult<Image<'a>> {
    let need = shape.iter().try_fold(1usize, |a, &d| a.checked_mul(d));
    match *shape {
        _ if need != Some(px.len()) => Err(PyValueError::new_err(format!("image of shape {shape:?} can't have {} bytes", px.len()))),
        [h, w, 3] => Ok(Image::rgb(w, h, px)),
        [h, w] => Ok(Image::gray(w, h, px)),
        _ => Err(PyValueError::new_err("image must be (H, W, 3) RGB or (H, W) gray")),
    }
}

/// A picture's flat bytes and its shape.
type Picture<'py> = (PyReadonlyArray1<'py, u8>, Vec<usize>);

/// How a printer's hatching looks, so pictures print in their right tones.
///
/// `ToneCurves()` is a color laser printer, which suits others roughly; it is
/// what `encode` uses unless told otherwise. To measure yours, print and
/// photograph the sheet that the `astrolabel calibrate` command makes; it
/// writes a file for `ToneCurves.from_json`.
#[pyclass(frozen, module = "astrolabel_chart")]
struct ToneCurves(CoreTones);

#[pymethods]
impl ToneCurves {
    #[new]
    fn new() -> Self {
        ToneCurves(CoreTones::default())
    }

    /// No correction: the coverage is the tone.
    #[staticmethod]
    fn linear() -> Self {
        ToneCurves(CoreTones::linear())
    }

    /// Curves from the text of a file that `astrolabel calibrate --tones` wrote.
    #[staticmethod]
    fn from_json(text: &str) -> PyResult<Self> {
        CoreTones::from_json(text).map(ToneCurves).map_err(|e| PyValueError::new_err(e.to_string()))
    }
}

/// `chart` with at most one of `url`, `text` and `data` as its payload.
fn carrying(chart: Chart, url: Option<String>, text: Option<String>, data: Option<Vec<u8>>) -> PyResult<Chart> {
    Ok(match (url, text, data) {
        (None, None, None) => chart,
        (Some(url), None, None) => chart.payload(Payload::Url(url)),
        (None, Some(text), None) => chart.payload(Payload::Text(text)),
        (None, None, Some(data)) => chart.payload(Payload::Data(data)),
        _ => return Err(PyValueError::new_err("give one of url, text and data")),
    })
}

/// Encodes a chart: four planes (C, M, Y, K), height × width, 1 where that
/// toner prints. One of `coverage` ((4,) or (height, width, 4) float32) and
/// `picture`; at most one of `url`, `text` and `data`.
#[pyfunction]
#[pyo3(signature = (width, height, coverage, picture, origin, dpi, cell_px, turn, tones, url, text, data))]
#[allow(clippy::too_many_arguments)]
fn encode<'py>(
    py: Python<'py>,
    width: usize,
    height: usize,
    coverage: Option<PyReadonlyArray1<'py, f32>>,
    picture: Option<Picture<'py>>,
    origin: (i64, i64),
    dpi: f64,
    cell_px: Option<f64>,
    turn: Option<f64>,
    tones: Option<&ToneCurves>,
    url: Option<String>,
    text: Option<String>,
    data: Option<Vec<u8>>,
) -> PyResult<[Bound<'py, PyArray2<u8>>; 4]> {
    let mut chart = Chart::new(width, height).origin(origin.0, origin.1).dpi(dpi);
    if let Some(px) = cell_px {
        chart = chart.cell_px(px);
    }
    if let Some(degrees) = turn {
        chart = chart.turn(degrees);
    }
    if let Some(curves) = tones {
        chart = chart.tones(&curves.0);
    }
    chart = carrying(chart, url, text, data)?;
    let planes = match (&coverage, &picture) {
        (None, Some((px, shape))) => {
            let picture = image(shape, px.as_slice()?)?;
            py.detach(|| chart.picture(&picture))
        }
        (Some(cov), None) => {
            let cov = cov.as_slice()?;
            match <[f32; 4]>::try_from(cov) {
                Ok(c) => py.detach(|| chart.coverage(|_, _| c)),
                Err(_) if Some(cov.len()) == width.checked_mul(height).and_then(|n| n.checked_mul(4)) => py.detach(|| {
                    chart.coverage(|x, y| {
                        let i = 4 * (y * width + x);
                        [cov[i], cov[i + 1], cov[i + 2], cov[i + 3]]
                    })
                }),
                Err(_) => return Err(PyValueError::new_err("coverage must hold 4 values or 4 per pixel")),
            }
        }
        _ => return Err(PyValueError::new_err("give one of coverage and picture")),
    };
    let [c, m, y, k] = planes.map_err(|e| PyValueError::new_err(e.to_string()))?;
    let arr = |v: Vec<u8>| PyArray1::from_vec(py, v).reshape([height, width]);
    Ok([arr(c)?, arr(m)?, arr(y)?, arr(k)?])
}

/// Encodes a chart for a screen: RGB, height × width × 3.
#[pyfunction]
#[pyo3(signature = (width, height, picture, origin, cell_px, turn, url, text, data))]
#[allow(clippy::too_many_arguments)]
fn encode_screen<'py>(
    py: Python<'py>,
    width: usize,
    height: usize,
    picture: Picture<'py>,
    origin: (i64, i64),
    cell_px: f64,
    turn: f64,
    url: Option<String>,
    text: Option<String>,
    data: Option<Vec<u8>>,
) -> PyResult<Bound<'py, PyArray3<u8>>> {
    let chart = carrying(Chart::new(width, height).origin(origin.0, origin.1).cell_px(cell_px).turn(turn), url, text, data)?;
    let picture = image(&picture.1, picture.0.as_slice()?)?;
    let rgb = py.detach(|| chart.screen(&picture)).map_err(|e| PyValueError::new_err(e.to_string()))?;
    PyArray1::from_vec(py, rgb).reshape([height, width, 3])
}

/// Decodes the chart at the image center.
#[pyfunction]
fn decode(py: Python<'_>, image_bytes: PyReadonlyArray1<'_, u8>, shape: Vec<usize>) -> PyResult<Fix> {
    let img = image(&shape, image_bytes.as_slice()?)?;
    py.detach(|| img.decode()).map(Fix::from).map_err(|e| decode_err(py, e))
}

/// Decodes the chart near where `previous` puts it.
#[pyfunction]
fn track(py: Python<'_>, image_bytes: PyReadonlyArray1<'_, u8>, shape: Vec<usize>, previous: &Fix) -> PyResult<Fix> {
    let img = image(&shape, image_bytes.as_slice()?)?;
    py.detach(|| img.track(&previous.core)).map(Fix::from).map_err(|e| decode_err(py, e))
}

/// (N, 2) chart cells (i, j), and (N, 2) image positions (x, y).
type Located<'py> = (Bound<'py, PyArray2<i64>>, Bound<'py, PyArray2<f64>>);

/// Every chart cell the image shows, and where its center is.
#[pyfunction]
fn locate<'py>(py: Python<'py>, image_bytes: PyReadonlyArray1<'py, u8>, shape: Vec<usize>, fix: &Fix) -> PyResult<Located<'py>> {
    let img = image(&shape, image_bytes.as_slice()?)?;
    let cells = py.detach(|| img.locate_cells(&fix.core));
    let ij: Vec<i64> = cells.iter().flat_map(|c| [c.i, c.j]).collect();
    let xy: Vec<f64> = cells.iter().flat_map(|c| [c.x, c.y]).collect();
    let n = cells.len();
    Ok((PyArray1::from_vec(py, ij).reshape([n, 2])?, PyArray1::from_vec(py, xy).reshape([n, 2])?))
}

/// Each cell's offset (chart cells) from the projective lattice that best fits
/// them all: (N, 2). NaN if fewer than 8 cells.
#[pyfunction]
fn residuals<'py>(py: Python<'py>, ij: PyReadonlyArray2<'py, i64>, xy: PyReadonlyArray2<'py, f64>) -> PyResult<Bound<'py, PyArray2<f64>>> {
    if ij.shape() != xy.shape() || ij.shape()[1] != 2 {
        return Err(PyValueError::new_err("ij and xy must both be (N, 2)"));
    }
    let (ij, xy) = (ij.as_slice()?, xy.as_slice()?);
    let cells: Vec<Cell> = ij.chunks(2).zip(xy.chunks(2)).map(|(a, b)| Cell { i: a[0], j: a[1], x: b[0], y: b[1] }).collect();
    let r: Vec<f64> = py.detach(|| astrolabel_core::lattice_residuals(&cells)).into_iter().flat_map(|(di, dj)| [di, dj]).collect();
    PyArray1::from_vec(py, r).reshape([cells.len(), 2])
}

/// A payload read: its kind ("url", "text" or "data") and the content.
type RawPayload = (&'static str, Py<PyAny>);

/// Gathers a chart's payload over any number of images.
#[pyclass(module = "astrolabel_chart")]
#[derive(Default)]
struct RawReader(CoreReader);

#[pymethods]
impl RawReader {
    #[new]
    fn new() -> Self {
        Self::default()
    }

    fn add(&mut self, py: Python<'_>, image_bytes: PyReadonlyArray1<'_, u8>, shape: Vec<usize>, fix: &Fix) -> PyResult<usize> {
        let img = image(&shape, image_bytes.as_slice()?)?;
        let reader = &mut self.0;
        Ok(py.detach(|| reader.add(&img, &fix.core)))
    }

    fn decode(&self, py: Python<'_>) -> Option<RawPayload> {
        let reader = &self.0;
        let (kind, content) = match py.detach(|| reader.decode())? {
            Payload::Url(s) => ("url", PyString::new(py, &s).into_any()),
            Payload::Text(s) => ("text", PyString::new(py, &s).into_any()),
            Payload::Data(b) => ("data", PyBytes::new(py, &b).into_any()),
        };
        Some((kind, content.unbind()))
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
    m.add("SYMBOLOGY_VERSION", astrolabel_core::SYMBOLOGY_VERSION)?;
    m.add("CHART_CELLS", astrolabel_core::CHART_CELLS)?;
    m.add("DEFAULT_TURN", astrolabel_core::DEFAULT_TURN)?;
    m.add("NoFixError", py.get_type::<NoFixError>())?;
    m.add("LowConfidenceError", py.get_type::<LowConfidenceError>())?;
    m.add_class::<Fix>()?;
    m.add_class::<ToneCurves>()?;
    m.add_class::<RawReader>()?;
    m.add_function(wrap_pyfunction!(encode, m)?)?;
    m.add_function(wrap_pyfunction!(encode_screen, m)?)?;
    m.add_function(wrap_pyfunction!(decode, m)?)?;
    m.add_function(wrap_pyfunction!(track, m)?)?;
    m.add_function(wrap_pyfunction!(locate, m)?)?;
    m.add_function(wrap_pyfunction!(residuals, m)?)?;
    m.add_function(wrap_pyfunction!(run_cli, m)?)?;
    Ok(())
}
