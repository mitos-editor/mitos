//! Static capabilities advertised by the server, before editor preferences
//! and per-document selectors are applied.

use crate::lsp::*;

pub fn goto_definition(capabilities: &ServerCapabilities) -> bool {
    matches!(
        capabilities.definition_provider,
        Some(OneOf::Left(true) | OneOf::Right(_))
    )
}

pub fn goto_declaration(capabilities: &ServerCapabilities) -> bool {
    matches!(
        capabilities.declaration_provider,
        Some(
            DeclarationCapability::Simple(true)
                | DeclarationCapability::RegistrationOptions(_)
                | DeclarationCapability::Options(_),
        )
    )
}

pub fn goto_type_definition(capabilities: &ServerCapabilities) -> bool {
    matches!(
        capabilities.type_definition_provider,
        Some(
            TypeDefinitionProviderCapability::Simple(true)
                | TypeDefinitionProviderCapability::Options(_)
                | TypeDefinitionProviderCapability::RegistrationOptions(_),
        )
    )
}

pub fn goto_implementation(capabilities: &ServerCapabilities) -> bool {
    matches!(
        capabilities.implementation_provider,
        Some(
            ImplementationProviderCapability::Simple(true)
                | ImplementationProviderCapability::Options(_)
                | ImplementationProviderCapability::RegistrationOptions(_),
        )
    )
}
