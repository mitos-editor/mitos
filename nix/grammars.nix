{
  stdenv,
  lib,
  linkFarm,
  fetchurl,
  includeGrammarIf ? _: true,
  grammarOverlays ? [ ],
  callPackage,
}:
let
  # Load the TOML
  mitosGrammarConfig = lib.importTOML ../languages.toml;

  # Load the grammar FOD hashes.
  nixGrammarLock = lib.importJSON ./grammar-sources.json;

  # All grammars are git grammars currently, this is future-proofing
  isGitGrammar = grammar: grammar ? source.git && grammar ? source.rev;

  # grammar builder
  buildGrammar = callPackage ./grammar-build.nix { };

  # If `use-grammars.only` is set, use only those grammars.
  # If `use-grammars.except` is set, use all other grammars.
  # Otherwise use all grammars.
  useGrammar =
    let
      hasOnly = mitosGrammarConfig ? use-grammars.only;
      hasExcept = mitosGrammarConfig ? use-grammars.except;
    in
    grammar:
    if hasOnly then
      builtins.elem grammar.name mitosGrammarConfig.use-grammars.only
    else if hasExcept then
      !(builtins.elem grammar.name mitosGrammarConfig.use-grammars.except)
    else
      true;

  # Filter the grammars to the ones that we must build
  grammarsToBuild = builtins.filter (
    g: (useGrammar g) && (isGitGrammar g) && (includeGrammarIf g)
  ) mitosGrammarConfig.grammar;

  updateHint = "Run 'cargo xtask update-nix-grammar-sources' to refresh nix/grammar-sources.json.";

  # Build an attrset of grammars that looks like:
  # {
  #    ${name} = built-grammar;
  # }
  #
  # Do not error if a grammar is missing or the files are mismatched.
  # Mitos will work fine without all grammars.
  builtGrammars = lib.foldr (
    grammar: grammarPkgSet:
    let
      name = grammar.name;
    in
    if nixGrammarLock ? ${name} then
      let
        locked = nixGrammarLock.${name};
        metadata =
          lib.warnIf (grammar.source.git != locked.git || grammar.source.rev != locked.rev)
            "Nix grammar lock file and languages.toml Git URL or revision differ for ${name}. Using the locked grammar. ${updateHint}"
            locked;
      in
      grammarPkgSet
      // {
        ${name} = buildGrammar {
          inherit name;
          version = metadata.rev;
          src = fetchurl {
            inherit (metadata) url hash;
          };
          subpath = grammar.source.subpath or null;
        };
      }
    else
      builtins.warn "Nix grammar lock file does not contain ${name}, skipping. ${updateHint}" grammarPkgSet
  ) { } grammarsToBuild;

  # Combine all overlays to one
  composedOverlays = lib.composeManyExtensions grammarOverlays;

  # Apply the overlays
  extensibleGrammars = lib.pipe builtGrammars [
    # We need to pretend this is a function
    lib.const
    # Extend the grammars with the overlays
    (lib.extends composedOverlays)
    # Make the overall pkgset extensible
    lib.makeExtensible
  ];

  extension = stdenv.hostPlatform.extensions.sharedLibrary;
in
# The attrset has some functions since it was extensible,
# so first filter those out.
# Then we must append the shared library extension to all the
# name so the symlinks have the correct name
linkFarm "consolidated-mitos-grammars" (
  lib.mapAttrs' (
    name: artifact: lib.nameValuePair (name + extension) "${artifact}/${name}${extension}"
  ) (lib.filterAttrs (lib.const lib.isDerivation) extensibleGrammars)
)
