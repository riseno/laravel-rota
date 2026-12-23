use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use laravel::http::Json;
use serde_json::json;

use crate::Error;

laravel::db::migrations!(pub(crate) fn migrations = "database/migrations");

/// Registers rotas: the `rota_*` migrations, a JSON body for the package's [`Error`]s, and
/// `rota:expire`, scheduled every minute.
///
/// ```no_run
/// use laravel::Application;
/// use laravel_rota::RotaServiceProvider;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(RotaServiceProvider::new());
/// });
/// # let _ = app;
/// ```
#[derive(Clone, Debug, Default)]
pub struct RotaServiceProvider;

impl RotaServiceProvider {
    /// The provider.
    ///
    /// ```
    /// let provider = laravel_rota::RotaServiceProvider::new();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl ServiceProvider for RotaServiceProvider {
    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());
        crate::console::register(app);
        // The short message and the code for a client, the hint for the developer alone...
        app.errors().render(|error: &Error, request, status| {
            if !request.expects_json() {
                return None;
            }
            let mut body = json!({ "message": error.to_string(), "code": error.code() });
            if laravel::config().app.debug {
                body["hint"] = json!(error.hint());
            }
            Some((status, Json(body)))
        });
    }
}
