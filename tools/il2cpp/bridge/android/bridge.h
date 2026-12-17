#ifndef DTNEXT_ANDROID_BRIDGE_H
#define DTNEXT_ANDROID_BRIDGE_H
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
/* Call only in the application process, after loading libdobby.so and the bridge.
 * files_directory: Context.getFilesDir(), as an absolute existing directory.
 * token: NULL to generate/reuse files/dtnext/bridge-token; otherwise 32..256
 *        ASCII alphanumeric, '-' or '_' characters. Never log the token.
 * Returns 0 when startup is accepted, -1 on validation/spawn failure. Readiness
 * is asynchronous (up to 120 seconds), observable through logcat and bridge RPC.
 * Repeating the same arguments is idempotent. Libraries must stay loaded until
 * process exit, including after logical Lua/trace hook uninstall.
 */
int32_t il2cpp_bridge_android_start(const char *files_directory, uint16_t port, const char *token);
#ifdef __cplusplus
}
#endif
#endif
