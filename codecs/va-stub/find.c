#include <dlfcn.h>
#include <string.h>
#include "names.h"
#define N (sizeof names / sizeof *names)
__attribute__((visibility("hidden"))) void *kf_va_table[N];
/* No libva here: every call fails, the first one (vaGetDisplayDRM) by saying "no display". */
static long fails(void) { return 0x14; /* VA_STATUS_ERROR_UNIMPLEMENTED */ }
static void *none(void) { return 0; }
static const char *text(int e) { (void)e; return "VA-API is not installed"; }
__attribute__((visibility("hidden"))) void *kf_va_find(int i) {
    /* Only by bare name from the system's own folders. Asking twice at once is harmless. */
    void *lib = dlopen(in_drm[i] ? "libva-drm.so.2" : "libva.so.2", RTLD_NOW | RTLD_LOCAL);
    void *f = lib ? dlsym(lib, names[i]) : 0;
    if (!f) f = !strcmp(names[i], "vaErrorStr") ? (void *)text : !strncmp(names[i], "vaGetDisplay", 12) || !strcmp(names[i], "vaQueryVendorString") ? (void *)none : (void *)fails;
    __atomic_store_n(&kf_va_table[i], f, __ATOMIC_RELEASE);
    return f;
}
