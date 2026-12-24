/* What the program needs from the generated code when that is a library; see
 * src/library.rs. Compiled with HD_LIBRARY, like the rest of it. */
#define HD_DEFINE
#include <stdint.h>
__declspec(dllexport) uint32_t *hd_trace, *hd_trace_count;
#include "hd_runtime.h"

__declspec(dllexport) const Function *const hd_table = hd_functions;
__declspec(dllexport) const uint32_t *const hd_table_size = &hd_function_count;
