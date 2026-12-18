#include <sys/types.h>
#include <sys/sysctl.h>
#include <stdlib.h>
#include <string.h>

// Read both names from one snapshot. A failed or truncated read falls back
// to pgrep in Rust, never to an "offline" indication.
int ml_tray_cores(void) {
    int mib[] = {CTL_KERN, KERN_PROC, KERN_PROC_ALL, 0};
    size_t bytes = 0;
    if (sysctl(mib, 4, NULL, &bytes, NULL, 0) != 0 || !bytes)
        return -1;

    struct kinfo_proc *list = malloc(bytes);
    if (!list)
        return -1;
    int mask = -1;
    if (sysctl(mib, 4, list, &bytes, NULL, 0) == 0 &&
        bytes && bytes % sizeof(*list) == 0) {
        mask = 0;
        for (size_t i = 0; i < bytes / sizeof(*list); ++i) {
            const char *name = list[i].kp_proc.p_comm;
            if (strcmp(name, "mihomo") == 0)
                mask |= 1;
            else if (strcmp(name, "meowz") == 0)
                mask |= 2;
        }
    }
    free(list);
    return mask;
}
