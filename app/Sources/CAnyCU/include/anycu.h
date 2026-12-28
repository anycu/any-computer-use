// C interface to AnyCU's Rust core (crates/anycu-ffi).
#pragma once
#include <stdbool.h>

typedef void (*us_event_callback)(const char *json, void *ctx);

/// Notes that a program of AnyCU has started (install.sh, SETTLE): the first thing in every mode.
void us_note_start(void);
/// Starts the runtime and the agent socket. NULL dir/socket = defaults.
bool us_start(const char *dir, const char *socket, us_event_callback cb, void *ctx);
/// Like us_start with the defaults; in dev builds the test environment applies
/// (ANYCU_DIR, ANYCU_SOCKET, ANYCU_SCOPE_*, ANYCU_EXIT_WITH_PID).
bool us_start_dev(us_event_callback cb, void *ctx);
/// True only in dev builds (cargo feature `dev`): the app honours ANYCU_DEV_HOOKS
/// (test hooks, no login item or shortcuts) only then.
bool us_is_dev(void);
/// JSON command → JSON reply (free with us_free).
char *us_command(const char *json);
void us_free(char *s);
/// Installs that version over the AnyCU.app in that folder (install.sh). Blocks; returns only when it failed: the reason.
char *us_update(const char *version, const char *folder);
/// Why the last update failed after the app had quit, once; NULL when it didn't.
char *us_update_failure(void);
/// Dev builds: where a test keeps its release. NULL: GitHub.
char *us_update_base(void);
/// What macOS allows this program, as the exit code of `--check-access [bundle id]`.
int us_check_access(const char *bundle_id);
/// Headless mode for tests; never returns.
int us_headless_main(void);
/// Dev/test CLI under the app's identity.
int us_cli_main(int argc, const char *const *argv);
