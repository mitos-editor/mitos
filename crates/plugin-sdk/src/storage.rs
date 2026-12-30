use crate::__private::bindings::mitos::plugin::editor;
use crate::Result;
use editor::StorageScope;

/// A resource borrowed for the duration of this callback.
pub struct Storage<'a, C> {
    pub(crate) context: &'a C,
}

impl<'a, C> Storage<'a, C> {
    pub fn user(&self) -> Values<'a, C> {
        Values {
            scope: StorageScope::User,
            _context: self.context,
        }
    }
    pub fn workspace(&self) -> Values<'a, C> {
        Values {
            scope: StorageScope::Workspace,
            _context: self.context,
        }
    }
    pub fn session(&self) -> Values<'a, C> {
        Values {
            scope: StorageScope::Session,
            _context: self.context,
        }
    }
}

/// Values belong to this plugin and are serialized as JSON.
pub struct Values<'a, C> {
    scope: StorageScope,
    _context: &'a C,
}

impl<C> Values<'_, C> {
    pub fn get<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        editor::storage_get(self.scope, key)?
            .map(|s| serde_json::from_str(&s).map_err(|error| error.to_string()))
            .transpose()
    }
}

// Providers, completers and previews can read cached values but cannot update them.
pub trait CanWrite {}

impl CanWrite for crate::CommandContext {}

impl CanWrite for crate::DocumentContext {}

impl CanWrite for crate::WorkspaceContext {}

impl CanWrite for crate::WorkspaceOpenContext {}

impl CanWrite for crate::PickerContext {}

impl<C: CanWrite> Values<'_, C> {
    pub fn set<T: serde::Serialize + ?Sized>(&self, key: &str, value: &T) -> Result {
        let text = serde_json::to_string(value).map_err(|error| error.to_string())?;
        editor::storage_set(self.scope, key, Some(&text))
    }
    pub fn remove(&self, key: &str) -> Result {
        editor::storage_set(self.scope, key, None)
    }
}
