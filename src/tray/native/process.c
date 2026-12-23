#include <sys/types.h>
#include <sys/sysctl.h>
#include <stdlib.h>
#include <string.h>

// Only exclude proven one-shot invocations. In particular, launchd services
// running as root may have inaccessible arguments and must still count.
int ml_core_check(pid_t pid) {
    int mib[] = {CTL_KERN, KERN_PROCARGS2, pid};
    size_t size = 0;
    if (sysctl(mib, 3, NULL, &size, NULL, 0) || size <= sizeof(int))
        return 0;
    char *buf = malloc(size);
    if (!buf)
        return 0;
    int check = 0;
    if (sysctl(mib, 3, buf, &size, NULL, 0) || size <= sizeof(int))
        goto done;
    int argc;
    memcpy(&argc, buf, sizeof(argc));
    // The executable path and NUL padding precede argv[0].
    char *end = buf + size;
    char *arg = memchr(buf + sizeof(int), 0, size - sizeof(int));
    if (!arg)
        goto done;
    while (arg < end && !*arg)
        ++arg;
    int value = 0;
    for (int i = 0; i < argc && arg < end; ++i) {
        char *next = memchr(arg, 0, end - arg);
        if (!next)
            break;
        if (i && !value) {
            if (!strcmp(arg, "-t") || !strcmp(arg, "-v") ||
                !strcmp(arg, "--test") || !strcmp(arg, "--version")) {
                check = 1;
                break;
            }
            // Only step over known options with a required value.
            if (strcmp(arg, "-d") && strcmp(arg, "-f"))
                break;
            value = 1;
        } else {
            value = 0;
        }
        arg = next + 1;
    }
done:
    free(buf);
    return check;
}

// Read both names from one snapshot. A failed or truncated read falls back
// to pgrep in Rust, never to an "offline" indication.
int ml_core_mask(pid_t *pid) {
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
            int bit = !strcmp(name, "mihomo") ? 1 : !strcmp(name, "meowz") ? 2 : 0;
            if (bit && !(mask & bit) && !ml_core_check(list[i].kp_proc.p_pid)) {
                mask |= bit;
                *pid = list[i].kp_proc.p_pid;
            }
        }
    }
    free(list);
    return mask;
}
