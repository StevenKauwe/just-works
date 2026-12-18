//! Actual TabICL models, fitted independently for each outcome. No synthetic scores.
use crate::{Kind, Prediction, Role, WorkRequest};
use jw_device::{Choice, Ran};
use priorworks::{
    csv::Schema,
    fit::{Accel, Attend, FitOpts, Kv},
    gpu::{Gpu, GpuWeights, NOT_TAKEN, VramTier},
    model::{Load, Model},
    predict::{IclWeights, PredictOpts, Stats},
    store::{Bundle, MemStore},
    table::{
        Classifier, ClassifierOpts, Regressor, fit_classifier_on_async, fit_regressor_on_async,
    },
};
use std::{collections::BTreeMap, sync::Arc};
/// Records from which `auto` fits and predicts on the GPU. Measured on an M2 Max: see the pull request.
pub const CARD_ROWS: usize = 200;
/// The CPU ran: on rayon's pool (every core natively, the threaded browser build's pool, or one thread in the
/// single-threaded browser build).
fn cpu(why: impl Into<String>) -> Ran {
    Ran::cpu(rayon::current_num_threads(), why)
}
struct Fitted {
    bundle: Arc<Bundle>,
    name: String,
    kind: Kind,
    schema: Schema,
    bytes: Arc<Vec<u8>>,
}
pub struct Oracle {
    reg: Option<Model>,
    class: Option<Model>,
    reg_bytes: Option<Vec<u8>>,
    class_bytes: Option<Vec<u8>>,
    fitted: Vec<Fitted>,
    choice: Choice,
    ran: Ran,
    tier: Option<Arc<VramTier>>,
    reg_gpu: Option<Arc<GpuWeights>>,
    class_gpu: Option<Arc<GpuWeights>>,
}
fn error(e: impl ToString) -> String {
    e.to_string()
}
fn model(bytes: Vec<u8>) -> Result<Model, String> {
    let bytes = priorworks::ckpt::bundle_bytes(bytes, false).map_err(error)?;
    Model::load(
        &Bundle::from_source(Box::new(Arc::new(bytes))).map_err(error)?,
        Load::Fit,
    )
    .map_err(error)
}
impl Oracle {
    pub fn new(reg: Option<Vec<u8>>, class: Option<Vec<u8>>) -> Self {
        Self {
            reg: None,
            class: None,
            reg_bytes: reg,
            class_bytes: class,
            fitted: vec![],
            choice: Choice::Cpu,
            ran: cpu("asked for"),
            tier: None,
            reg_gpu: None,
            class_gpu: None,
        }
    }
    pub fn device(&self) -> Ran {
        self.ran.clone()
    }
    fn drop_card(&mut self, why: String) {
        self.tier = None;
        self.reg_gpu = None;
        self.class_gpu = None;
        self.ran = cpu(why);
    }
    pub async fn fit(
        &mut self,
        req: &WorkRequest,
        device: Choice,
        cancelled: impl Fn() -> bool,
    ) -> Result<(), String> {
        self.choice = device;
        self.drop_card("asked for".into());
        self.fitted.clear();
        let mut card = if device == Choice::Auto && req.dataset.rows.len() < CARD_ROWS {
            Err(format!(
                "fewer than {CARD_ROWS} records: the CPU finishes the tournament before the GPU is ready"
            ))
        } else {
            Gpu::open(device).await?.map(Arc::new)
        };
        'fit: loop {
            let (names, features) = feature_rows(req, &req.dataset.rows, false)?;
            for (idx, c) in req
                .columns
                .iter()
                .enumerate()
                .filter(|(_, c)| c.role == Role::Output)
            {
                if cancelled() {
                    return Err("Tournament cancelled".into());
                }
                let mut table = vec![
                    names
                        .iter()
                        .cloned()
                        .chain(std::iter::once(c.name.clone()))
                        .collect::<Vec<_>>(),
                ];
                for (r, x) in req.dataset.rows.iter().zip(&features) {
                    if let Some(y) = r.get(idx).filter(|v| !v.trim().is_empty()) {
                        let mut row = x.clone();
                        row.push(y.clone());
                        table.push(row);
                    }
                }
                if table.len() < 11 {
                    return Err(format!("{} needs at least 10 labelled rows", c.name));
                }
                let store = MemStore::new();
                let mut opts = ClassifierOpts {
                    n_estimators: 1,
                    fit: FitOpts {
                        kv: Kv::I16,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                if let Ok(g) = &card {
                    opts.fit.accel = Accel(Some(g.clone()));
                }
                let (schema, result) = match c.kind {
                    Kind::Number => {
                        if self.reg.is_none() {
                            self.reg = Some(model(
                                self.reg_bytes.take().ok_or("Regressor weights missing")?,
                            )?);
                        }
                        let (schema, x, y) =
                            Schema::learn_numeric(&table, &c.name).map_err(error)?;
                        let result = fit_regressor_on_async(
                            self.reg.as_ref().ok_or("Regressor missing")?,
                            &x,
                            &y,
                            y.len(),
                            schema.columns.len(),
                            Box::new(store.clone()),
                            &opts,
                            &[("table/schema", schema.to_text().as_bytes())],
                        )
                        .await;
                        (schema, result)
                    }
                    Kind::Category => {
                        if self.class.is_none() {
                            self.class = Some(model(
                                self.class_bytes
                                    .take()
                                    .ok_or("Classifier weights missing")?,
                            )?);
                        }
                        let (schema, x, y) = Schema::learn(&table, &c.name).map_err(error)?;
                        if !(2..=20).contains(&schema.labels.len()) {
                            return Err("Classification needs 2-20 classes".into());
                        }
                        let result = fit_classifier_on_async(
                            self.class.as_ref().ok_or("Classifier missing")?,
                            &x,
                            &y,
                            y.len(),
                            schema.columns.len(),
                            Box::new(store.clone()),
                            &opts,
                            &[("table/schema", schema.to_text().as_bytes())],
                        )
                        .await;
                        (schema, result)
                    }
                };
                if let Err(e) = result {
                    if card.is_err() {
                        return Err(error(e));
                    }
                    card = Err(device.fall_back(&e)?);
                    self.fitted.clear();
                    continue 'fit;
                }
                let bytes = Arc::new(store.bytes());
                let bundle = Arc::new(Bundle::from_source(Box::new(bytes.clone())).map_err(error)?);
                self.fitted.push(Fitted {
                    name: c.name.clone(),
                    kind: c.kind.clone(),
                    schema,
                    bytes,
                    bundle,
                });
            }
            break;
        }
        let g = match card {
            Err(why) => {
                self.ran = cpu(why);
                return Ok(());
            }
            Ok(g) => g,
        };
        let reg = self
            .reg
            .as_ref()
            .filter(|_| self.fitted.iter().any(|f| f.kind == Kind::Number));
        let class = self
            .class
            .as_ref()
            .filter(|_| self.fitted.iter().any(|f| f.kind == Kind::Category));
        if reg.into_iter().chain(class).any(|m| !g.takes(m)) {
            self.ran = cpu(NOT_TAKEN);
            return Ok(());
        }
        let tier = VramTier::new(g.clone(), usize::MAX, usize::MAX);
        let reg = reg.map(|m| g.weights(m));
        let class = class.map(|m| g.weights(m));
        for f in &self.fitted {
            let weights = match f.kind {
                Kind::Number => &reg,
                Kind::Category => &class,
            }
            .as_ref()
            .ok_or("GPU weights missing")?;
            tier.preload_bundle("idw", &f.name, &f.bundle, weights)
                .map_err(error)?;
        }
        self.reg_gpu = reg;
        self.class_gpu = class;
        self.tier = Some(tier);
        self.ran = g.ran.clone();
        Ok(())
    }
    /// The fitted models, one per outcome in the order of the request's columns: the outcome's name and a
    /// priorworks bundle that holds its schema (`table/schema`), as `priorworks fit` writes one, so that
    /// priorworks can predict with it from a table whose columns are the inputs.
    pub fn models(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.fitted
            .iter()
            .map(|f| (f.name.as_str(), f.bytes.as_slice()))
    }
    pub async fn predict(
        &mut self,
        req: &WorkRequest,
        rows: &[Vec<String>],
    ) -> Result<BTreeMap<String, Vec<Prediction>>, String> {
        let (names, values) = feature_rows(req, rows, true)?;
        let table: Vec<_> = std::iter::once(names).chain(values).collect();
        loop {
            let result: Result<_, String> = async {
                let mut out = BTreeMap::new();
                for f in &self.fitted {
                    let x = f.schema.features(&table).map_err(error)?;
                    let b = &f.bundle;
                    let opts = if let Some(tier) = &self.tier {
                        let weights = match f.kind {
                            Kind::Number => &self.reg_gpu,
                            Kind::Category => &self.class_gpu,
                        }
                        .as_ref()
                        .ok_or("GPU weights missing")?;
                        PredictOpts {
                            accel: Some(tier.handle("idw", &f.name, b.clone(), weights.clone())),
                            rows_per_pass: rows.len().max(1),
                            ..Default::default()
                        }
                    } else {
                        PredictOpts {
                            rows_per_pass: 256,
                            ..Default::default()
                        }
                    };
                    let predictions = match f.kind {
                        Kind::Number => {
                            let r = Regressor::open(b)
                                .map_err(error)?
                                .predict_async(
                                    self.reg.as_ref().ok_or("Regressor missing")?,
                                    &mut IclWeights::Resident,
                                    &x,
                                    rows.len(),
                                    &[0.05, 0.95],
                                    &opts,
                                    &Stats::default(),
                                )
                                .await
                                .map_err(error)?;
                            (0..rows.len())
                                .map(|i| Prediction::Numeric {
                                    mean: r.mean[i],
                                    median: r.median[i],
                                    q05: r.quantiles[2 * i],
                                    q95: r.quantiles[2 * i + 1],
                                })
                                .collect()
                        }
                        Kind::Category => {
                            let p = Classifier::open(b)
                                .map_err(error)?
                                .predict_proba_async(
                                    self.class.as_ref().ok_or("Classifier missing")?,
                                    &mut IclWeights::Resident,
                                    &x,
                                    rows.len(),
                                    &opts,
                                    &Stats::default(),
                                )
                                .await
                                .map_err(error)?;
                            let k = f.schema.labels.len();
                            p.chunks_exact(k)
                                .map(|p| Prediction::Categorical {
                                    labels: f.schema.labels.clone(),
                                    proba: p.to_vec(),
                                })
                                .collect()
                        }
                    };
                    if let Some(e) = self.tier.as_ref().and_then(|tier| tier.last_error()) {
                        return Err(e);
                    }
                    out.insert(f.name.clone(), predictions);
                }
                Ok(out)
            }
            .await;
            match result {
                Err(e) if self.tier.is_some() => self.drop_card(self.choice.fall_back(&e)?),
                other => return other,
            }
        }
    }
}
fn feature_rows(
    req: &WorkRequest,
    rows: &[Vec<String>],
    candidate: bool,
) -> Result<(Vec<String>, Vec<Vec<String>>), String> {
    let inputs: Vec<_> = req
        .columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c.role == Role::Input)
        .collect();
    if inputs.is_empty() {
        return Err("Choose at least one input".into());
    }
    let mut names = vec![];
    for (_, c) in &inputs {
        if let Some(l) = &c.lookup {
            for &field in &l.fields {
                let name = l.table.headers.get(field).ok_or("Lookup field missing")?;
                names.push(format!("{}.{}", l.alias, name));
            }
        } else {
            names.push(c.name.clone());
        }
    }
    if names.is_empty() {
        return Err("Choose at least one feature".into());
    }
    let values = rows
        .iter()
        .map(|r| {
            let mut out = vec![];
            for (j, (idx, c)) in inputs.iter().enumerate() {
                let v = r
                    .get(if candidate { j } else { *idx })
                    .cloned()
                    .unwrap_or_default();
                if let Some(l) = &c.lookup {
                    if v.is_empty() {
                        out.extend(l.fields.iter().map(|_| String::new()));
                        continue;
                    }
                    let found = l
                        .table
                        .rows
                        .iter()
                        .find(|row| row.get(l.key) == Some(&v))
                        .ok_or_else(|| format!("No lookup key {v} for {}", c.name))?;
                    for &field in &l.fields {
                        out.push(found.get(field).cloned().unwrap_or_default());
                    }
                } else {
                    out.push(v);
                }
            }
            Ok(out)
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok((names, values))
}
