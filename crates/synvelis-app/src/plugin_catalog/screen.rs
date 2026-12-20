//! Read-only, bounded product catalog surface. Candidate metadata is not
//! confirmed membership, and neither is a load authorization.
use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use super::{PluginCatalog, ScanStatus};
use crate::screens::{key, panel};
use ruviform_ui::view::{
    A11ySpec, CellValue, ComponentSpec, ComponentVisualState, LabelSpec, TabSpec, TableSpec,
};

const DISPLAY_ROWS: usize = 16;

#[derive(Clone, Copy, Default)]
enum Refresh {
    #[default]
    Dirty,
    At(Instant),
    Stable,
}

/// Invalidated on trusted mutable access; the single monotonic deadline
/// also refreshes the screen if a silent worker never triggers an event.
#[derive(Default)]
pub(crate) struct ScreenCache(Cell<Refresh>);

impl ScreenCache {
    pub(crate) const fn invalidate(&mut self) {
        *self.0.get_mut() = Refresh::Dirty;
    }

    pub(crate) fn refresh(
        &self,
        panel: &mut Option<Rc<ComponentSpec>>,
        catalog: &PluginCatalog,
        now: Instant,
    ) {
        match self.0.get() {
            Refresh::Stable => return,
            Refresh::At(deadline) if now < deadline => return,
            _ => {}
        }
        *panel = Some(Rc::new(spec(catalog, now)));
        let refresh = catalog
            .current
            .as_ref()
            .filter(|batch| {
                now < batch.deadline
                    && batch
                        .results
                        .iter()
                        .any(|(_, status)| matches!(status, ScanStatus::Pending))
            })
            .map_or(Refresh::Stable, |batch| Refresh::At(batch.deadline));
        self.0.set(refresh);
    }
}

pub(crate) fn tab(content: Option<&ComponentSpec>) -> TabSpec {
    TabSpec {
        key: key("tab.plugins"),
        title: "Plugins".to_owned(),
        child: Box::new(content.cloned().unwrap_or_else(unobserved)),
    }
}

fn unobserved() -> ComponentSpec {
    panel(
        "plugins.panel",
        Some("Plugin catalog"),
        vec![label("plugins.status", "Catalog not observed".to_owned())],
    )
}

fn label(id: &str, text: String) -> ComponentSpec {
    ComponentSpec::Label(LabelSpec {
        key: key(id),
        text,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

fn table<const N: usize>(
    id: &str,
    caption: &str,
    columns: [&str; N],
    rows: impl Iterator<Item = [String; N]>,
) -> ComponentSpec {
    ComponentSpec::Table(TableSpec {
        key: key(id),
        columns: columns.map(str::to_owned).to_vec(),
        rows: rows
            .take(DISPLAY_ROWS)
            .map(|row| row.into_iter().map(|s| Some(CellValue::Text(s))).collect())
            .collect(),
        selection: None,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec {
            label: Some(caption.to_owned()),
            ..A11ySpec::default()
        },
    })
}

fn spec(catalog: &PluginCatalog, now: Instant) -> ComponentSpec {
    let mut children = vec![label(
        "plugins.status",
        "Read-only metadata. Scanning is unavailable here; no plugin is loaded by this view."
            .to_owned(),
    )];
    if let Some(generation) = catalog.confirmed_generation() {
        let n = catalog.entries().len();
        children.push(label(
            "plugins.confirmed.status",
            format!(
                "Confirmed catalog {generation}: showing {} of {n} classes",
                n.min(DISPLAY_ROWS)
            ),
        ));
        children.push(table(
            "plugins.confirmed",
            "Confirmed plugin metadata",
            ["Format", "Class ID", "Name", "Version", "Module SHA-256"],
            catalog.entries().iter().map(|r| {
                [
                    r.ticket.format().as_str().to_owned(),
                    r.descriptor.id.clone(),
                    r.descriptor.name.clone(),
                    r.descriptor.version.clone(),
                    r.ticket.digest().as_str().to_owned(),
                ]
            }),
        ));
    } else {
        children.push(label(
            "plugins.confirmed.status",
            "No confirmed catalog".to_owned(),
        ));
    }
    if let Some(batch) = &catalog.current {
        let n = batch.results.len();
        let state = if batch.cancelled {
            "cancelled"
        } else {
            "not published"
        };
        children.push(label(
            "plugins.candidate.status",
            format!(
                "Candidate {} ({state}): showing {} of {n} modules",
                batch.generation,
                n.min(DISPLAY_ROWS)
            ),
        ));
        children.push(table(
            "plugins.candidate",
            "Candidate modules, not confirmed",
            ["Format", "Module SHA-256", "Status", "Classes"],
            batch.results.iter().map(|(ticket, status)| {
                let (state, classes) = match status.at_deadline(now >= batch.deadline) {
                    ScanStatus::Pending => ("pending".to_owned(), None),
                    ScanStatus::Verified(rows) => ("verified".to_owned(), Some(rows.len())),
                    ScanStatus::Rejected(reason) => (format!("rejected: {}", reason.tag()), None),
                    ScanStatus::TimedOut => ("timed-out".to_owned(), None),
                    ScanStatus::Cancelled => ("cancelled".to_owned(), None),
                };
                [
                    ticket.format().as_str().to_owned(),
                    ticket.digest().as_str().to_owned(),
                    state,
                    classes.map_or_else(String::new, |n| n.to_string()),
                ]
            }),
        ));
    } else {
        children.push(label("plugins.candidate.status", "No candidate".to_owned()));
    }
    panel("plugins.panel", Some("Plugin catalog"), children)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_catalog::scanner::ApprovedScanGrant;
    use crate::plugin_registry::PluginArtifactFormat;
    use ruviform_plugin_core::ArtifactSha256;
    use std::time::Duration;

    #[test]
    fn silent_generation_refreshes_only_at_its_deadline_without_retiring_its_ticket() {
        let root = synvelis_test_support::test_tmp_dir();
        let pin = ArtifactSha256::new("0".repeat(64)).unwrap();
        let grant = ApprovedScanGrant::new(
            PluginArtifactFormat::Clap,
            root.join("screen-fixture-module"),
            pin.clone(),
            root.join("screen-fixture-runner"),
            pin,
        )
        .unwrap();
        let mut catalog = PluginCatalog::default();
        let now = Instant::now();
        let deadline = now + Duration::from_secs(10);
        let tickets = catalog
            .begin_isolated_scan(&[grant], now, deadline)
            .unwrap();
        let cache = ScreenCache::default();
        let mut panel = None;
        cache.refresh(&mut panel, &catalog, now);
        let first = Rc::clone(panel.as_ref().unwrap());
        let just_before_deadline = deadline.checked_sub(Duration::from_nanos(1)).unwrap();
        cache.refresh(&mut panel, &catalog, just_before_deadline);
        assert!(Rc::ptr_eq(panel.as_ref().unwrap(), &first));
        cache.refresh(&mut panel, &catalog, deadline);
        let expired = Rc::clone(panel.as_ref().unwrap());
        assert_ne!(first, expired);
        assert_eq!(catalog.status(&tickets[0]), Some(&ScanStatus::Pending));
        cache.refresh(&mut panel, &catalog, deadline + Duration::from_secs(1));
        assert!(Rc::ptr_eq(panel.as_ref().unwrap(), &expired));
    }
}
