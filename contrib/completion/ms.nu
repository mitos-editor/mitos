# Completions for Mitos: <https://github.com/mitos-editor/mitos>
#
# NOTE: the `+N` syntax is not supported in Nushell (https://github.com/nushell/nushell/issues/13418)
#       so it has not been specified here and will not be proposed in the autocompletion of Nushell.
#       The help message won't be overridden though, so it will still be present here

def health_categories [] {
    let languages = ^ms --health all-languages | detect columns | get Language | where { $in != null }
    let completions = [ "all", "clipboard", "languages", "all-languages" ] | append $languages
    return $completions
}

def grammar_categories [] { ["fetch", "build"] }

# A post-modern text editor.
export extern ms [
    --help(-h),                                 # Prints help information
    --summary,                                  # Show compact health results (requires --health)
    --no-color,                                 # Disable health output styling (requires --health)
    --strict,                                   # Bail on error for commands that can fail
    --tutor,                                    # Loads the tutorial
    --no-restore,                               # Start without restoring or saving a session
    --listen: string,                            # Accept local requests under this name
    --share-selection,                           # Allow requests for selected text
    --remote: string,                            # Send a request to a named editor
    --health: string@health_categories,         # Checks for potential errors in editor setup
    --grammar(-g): string@grammar_categories,   # Fetches or builds tree-sitter grammars listed in `languages.toml`
    --config(-c): glob,                         # Specifies a file to use for configuration
    -v,                                         # Increases logging verbosity each use for up to 3 times
    --log: glob,                                # Specifies a file to use for logging
    --version(-V),                              # Prints version information
    --vsplit,                                   # Splits all given files vertically into different windows
    --hsplit,                                   # Splits all given files horizontally into different windows
    --working-dir(-w): glob,                    # Specify an initial working directory
    ...files: glob,                             # Sets the input file to use, position can also be specified via file[:row[:col]]
]
