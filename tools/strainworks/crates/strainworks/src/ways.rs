//! The way up to print a part: layers come apart sooner than they tear, so it matters which way they lie.
use crate::{Case, Choice, Error, Material, Options, Part, Report};
use serde::Serialize;

/// How a part fares when one of its axes is up on the bed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Way {
    /// `x`, `y` or `z`: the axis of the model that stands up from the bed. Which end of it is up makes no difference
    /// to how strong the part is.
    pub up: char,
    /// What happens to it, in the model's own axes.
    pub report: Report,
}

/// A point's x, y and z once axis `k` is called `(k + by) % 3`. Going round keeps left and right as they are.
pub(crate) fn renamed(p: [f64; 3], by: usize) -> [f64; 3] {
    std::array::from_fn(|k| p[(k + 3 - by) % 3])
}

impl Part {
    /// Push on it as printed each of the three ways up, the strongest first: the one that could be pushed hardest
    /// before the plastic has all it takes once.
    pub async fn ways(
        &self,
        material: &Material,
        case: &Case,
        options: &Options,
        device: Choice,
    ) -> Result<Vec<Way>, Error> {
        // Where each breaks at last takes many rounds more, and the order is by `margin`.
        let options = &Options {
            breaks: false,
            ..*options
        };
        let mut ways = Vec::new();
        for (axis, up) in ['x', 'y', 'z'].into_iter().enumerate() {
            let by = 2 - axis;
            let turned = Part {
                triangles: self
                    .triangles
                    .iter()
                    .map(|t| t.map(|p| renamed(p, by)))
                    .collect(),
            };
            let case = Case {
                hold: case.hold.iter().map(|r| r.renamed(by)).collect(),
                push: case.push.renamed(by),
                toward: renamed(case.toward, by),
                ..case.clone()
            };
            let mut report = turned.bend(material, &case, options, device).await?.report;
            let back = (3 - by) % 3;
            report.stretched.at = renamed(report.stretched.at, back);
            report.layers.at = renamed(report.layers.at, back);
            report.cell = renamed(report.cell, back);
            ways.push(Way { up, report });
        }
        ways.sort_by(|a, b| b.report.margin.total_cmp(&a.report.margin));
        Ok(ways)
    }
}
