# `config --set`: writing one value into the config file

`ferret config` prints the effective configuration. `--set key=value` and `--unset key` edit the file
that produces it: `$FERRET_CONFIG`, else `<data dir>/config.toml`.

The command is the only writer of that file, and it is deliberately strict — the failure it exists to
prevent is a config that looks edited and changes nothing.

## The rules

1. **The candidate file is loaded before it is written.** The text is parsed as TOML, applied, and
   then run through the same `Config::load_with` every command uses. A file that fails validation is
   never left on disk, because a broken config turns every later command into an error and the user
   was trying to avoid an editor.
2. **A key the file layer would ignore is refused.** `--set learn_routin=false` fails with
   `unknown config key`; a key that exists on `Config` but is not read from the file fails with
   "the file layer does not read … (it would be written and ignored)". The check is *reload and
   compare*, not a hand-maintained list that can fall behind the struct.
3. **Values are TOML when they parse as TOML, strings otherwise.** `--set learn_routing=false` sets a
   boolean; `--set rerank_model=bge-reranker` sets the string `"bge-reranker"`; `--set no_proxy='["a","b"]'`
   sets an array. A value containing a newline is always a string.
4. **The write is atomic and private.** Temp file in the same directory, `0600` on unix (this file may
   hold an API key), then a rename. The mode is set before the rename, so the file is never briefly
   world-readable.
5. **The environment is not consulted while validating.** A shell with `FERRET_PROXY_URL` set can
   still write a different `proxy_url` for the next run; the outcome carries a note when an
   environment variable will win anyway, so the surprise is in the output rather than the result.
6. **Writing the same value again is not a write.** `written: false` when the file already says it.

## Output

```
{ path, written, changed[], notes[] }
```

`changed` lists the keys in request order; `notes` carries the environment-override sentence and "x
was not set in …" for an `--unset` of a key that was absent. `ferret config` with neither flag prints
the effective configuration, unchanged.

## Acceptance

| pin | means |
|---|---|
| a set round-trips through the loader | `edit::tests::a_set_writes_a_value_the_loader_reads_back` |
| a bare word is a string, `false` is a boolean | `edit::tests::a_string_value_stays_a_string` |
| an unknown key is refused and no file is created | `edit::tests::an_unknown_key_is_refused_and_nothing_is_written` |
| a value that fails validation is refused | `edit::tests::a_value_that_fails_validation_is_refused` |
| `--unset` removes, and says when it was absent | `edit::tests::unset_removes_a_key_and_says_when_it_was_absent` |
| an environment override is reported | `edit::tests::an_environment_variable_that_wins_is_reported` |
| the file is `0600` | `edit::tests::the_file_is_private` |
| the CLI writes, reloads, and refuses a typo | `ferret-cli/tests/offline_commands.rs::config_set_writes_a_value_and_refuses_an_unknown_key` |
