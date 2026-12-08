//! Isolated-world evaluation: the driver's reads happen where the page cannot watch them.
//!
//! The driver's own evaluation path is `Runtime.evaluate` against the **main world** — the JavaScript
//! realm the page's scripts run in. Two things follow, and both are detectable:
//!
//! 1. A page can wrap the globals the driver touches (`XMLSerializer.prototype.serializeToString`,
//!    `Function.prototype.toString`, `Object.defineProperty`) and see a caller that is not its own
//!    code.
//! 2. `Runtime.enable` has to stay on for the driver to learn context ids, and a client that is
//!    listening is what a console trap catches.
//!
//! An isolated world is a separate realm over the same DOM: `document` is shared, `window` is not.
//! That is exactly the split this layer needs — every read this crate performs is a DOM read, and no
//! page variable is ever read — so the work moves into a world the page cannot hook, and `Runtime` is
//! switched off before the document runs.
//!
//! # Why a context id and not `Page::evaluate`
//!
//! `Page::evaluate` fills in the *main* world's context id, which is the leak. `Runtime.evaluate`
//! accepts an explicit `contextId` and works with the domain disabled; `Page.createIsolatedWorld`
//! returns that id directly, without needing `Runtime.executionContextCreated` events. The two
//! commands are enough, and they are what this module is.
//!
//! # When the world disappears
//!
//! A full navigation destroys every context in the frame. The world is therefore opened *after* the
//! document exists and reopened on demand: an evaluation that fails with a missing context is retried
//! once against a fresh world, which also covers an action that clicked its way to another page.

use std::sync::Mutex;

use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::page::{CreateIsolatedWorldParams, GetFrameTreeParams};
use chromiumoxide::cdp::js_protocol::runtime::{DisableParams, EvaluateParams, ExecutionContextId};
use serde::de::DeserializeOwned;

/// The world's name, as it appears in `Runtime.executionContextCreated` if anyone is listening.
pub const WORLD_NAME: &str = "ferret";

/// A handle to one frame's isolated world, opened lazily and reopened after a navigation.
pub struct World {
    context: Mutex<Option<ExecutionContextId>>,
}

impl World {
    /// A handle with no world yet. The first evaluation opens one.
    pub fn lazy() -> Self {
        Self {
            context: Mutex::new(None),
        }
    }

    /// Open the world now, so a caller that wants to fail early can.
    pub async fn open(page: &Page) -> Result<Self, String> {
        let world = Self::lazy();
        world.context(page).await?;
        Ok(world)
    }

    /// Forget the current world; the next evaluation opens a new one.
    pub fn invalidate(&self) {
        if let Ok(mut context) = self.context.lock() {
            *context = None;
        }
    }

    /// The current context id, opening a world when there is none.
    async fn context(&self, page: &Page) -> Result<ExecutionContextId, String> {
        if let Ok(context) = self.context.lock()
            && let Some(context) = *context
        {
            return Ok(context);
        }
        let frame_id = main_frame_id(page).await?;
        let params = CreateIsolatedWorldParams {
            frame_id,
            world_name: Some(WORLD_NAME.to_string()),
            // Universal access is not granted: the world reads the DOM, and the DOM is the same
            // object graph for every world. A grant would widen the world's reach for no gain.
            grant_univeral_access: None,
        };
        let context = page
            .execute(params)
            .await
            .map_err(|error| format!("could not open the isolated world: {error}"))?
            .result
            .execution_context_id;
        if let Ok(mut slot) = self.context.lock() {
            *slot = Some(context);
        }
        Ok(context)
    }

    /// Evaluate `expression` in the world and return its value.
    ///
    /// A missing context is retried once against a fresh world: a navigation, or an action that
    /// clicked to another page, destroys the context without telling anyone that is not listening.
    pub async fn eval(&self, page: &Page, expression: impl Into<String>) -> Result<Value, String> {
        let expression = expression.into();
        let mut retried = false;
        loop {
            let context = self.context(page).await?;
            match evaluate(page, context, &expression).await {
                Ok(value) => return Ok(value),
                Err(error) if !retried && is_missing_context(&error) => {
                    retried = true;
                    self.invalidate();
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Evaluate and deserialize, for the reads that have a known shape.
    pub async fn value<T: DeserializeOwned>(
        &self,
        page: &Page,
        expression: impl Into<String>,
    ) -> Result<T, String> {
        let value = self.eval(page, expression).await?;
        serde_json::from_value(value).map_err(|error| format!("unexpected value: {error}"))
    }
}

/// The page's HTML, read in the world.
///
/// The same expression the driver's own `content()` uses, so the output does not change — only the
/// realm it runs in.
pub const CONTENT_EXPRESSION: &str = r#"(() => {
  let out = '';
  if (document.doctype) out += new XMLSerializer().serializeToString(document.doctype);
  if (document.documentElement) out += document.documentElement.outerHTML;
  return out;
})()"#;

/// Switch the page's `Runtime` domain off.
///
/// Best effort, and deliberately not fatal: the observable gain is that no client is listening while
/// the page's scripts run, and the reads themselves already happen in the world above. A browser that
/// refuses the command keeps the leak and says so in the log.
pub async fn disable_runtime(page: &Page) {
    if let Err(error) = page.execute(DisableParams::default()).await {
        tracing::warn!(%error, "could not disable the Runtime domain; the CDP leak remains");
    }
}

async fn main_frame_id(
    page: &Page,
) -> Result<chromiumoxide::cdp::browser_protocol::page::FrameId, String> {
    let tree = page
        .execute(GetFrameTreeParams::default())
        .await
        .map_err(|error| format!("could not read the frame tree: {error}"))?;
    Ok(tree.result.frame_tree.frame.id)
}

async fn evaluate(
    page: &Page,
    context: ExecutionContextId,
    expression: &str,
) -> Result<Value, String> {
    let mut params = EvaluateParams::new(expression);
    params.context_id = Some(context);
    // Values, not handles: the caller wants JSON, and a handle would outlive the world.
    params.return_by_value = Some(true);
    params.await_promise = Some(true);
    let returns = page
        .execute(params)
        .await
        .map_err(|error| error.to_string())?;
    if let Some(details) = returns.result.exception_details {
        return Err(format!(
            "evaluation threw: {}",
            details
                .exception
                .as_ref()
                .and_then(|exception| exception.description.clone())
                .unwrap_or_else(|| details.text.clone())
        ));
    }
    Ok(returns.result.result.value.unwrap_or(Value::Null))
}

/// Does this error mean the context went away rather than the expression failed?
fn is_missing_context(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    error.contains("cannot find context")
        || error.contains("execution context was destroyed")
        || error.contains("inspected target navigated or closed")
        || error.contains("no context with given id")
}

use serde_json::Value;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_context_is_recognised_in_the_shapes_cdp_uses() {
        for error in [
            "Cannot find context with specified id",
            "Execution context was destroyed.",
            "Inspected target navigated or closed",
            "No context with given id",
        ] {
            assert!(is_missing_context(error), "{error}");
        }
        assert!(!is_missing_context("SyntaxError: Unexpected token"));
        assert!(!is_missing_context(
            "could not open the isolated world: timeout"
        ));
    }

    /// One evaluation path, or the hygiene is only a convention. `Page::evaluate` and
    /// `Page::content` fill in the main world's context id, so neither may appear in this crate.
    #[test]
    fn nothing_in_this_crate_evaluates_in_the_main_world() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut offenders = Vec::new();
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("source tree") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                    continue;
                }
                if path.file_name().and_then(|n| n.to_str()) == Some("world.rs") {
                    continue;
                }
                let source = std::fs::read_to_string(&path).expect("source file");
                for (number, line) in source.lines().enumerate() {
                    let code = line.split("//").next().unwrap_or_default();
                    if code.contains(".evaluate(") || code.contains(".content()") {
                        offenders.push(format!("{}:{}", path.display(), number + 1));
                    }
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "main-world evaluation outside the world module: {offenders:?}"
        );
    }

    #[test]
    fn the_content_expression_serialises_the_document_the_way_the_driver_did() {
        // Pinned because the output shape is contract: a doctype first, then the document element.
        assert!(CONTENT_EXPRESSION.contains("document.doctype"));
        assert!(CONTENT_EXPRESSION.contains("document.documentElement.outerHTML"));
        assert!(CONTENT_EXPRESSION.contains("XMLSerializer"));
    }
}
