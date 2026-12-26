/*
 * ps5-sysprobed: PS5 hardware, storage, VideoOut & module probe C shim.
 *
 * SPDX-License-Identifier: GPL-3.0-only
 */

#include <dlfcn.h>
#include <errno.h>
#include <ps5/kernel.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/statvfs.h>
#include <sys/sysctl.h>
#include <sys/time.h>
#include <sys/types.h>
#include <sys/user.h>
#include <unistd.h>

typedef int (*temp_fn_t)(int *out_temp);
typedef int (*vo_open_t)(int32_t user_id, int32_t bus_type, int32_t index, const void *param);
typedef int (*vo_close_t)(int32_t handle);

typedef struct {
    uint32_t full_width;
    uint32_t full_height;
    uint32_t pane_width;
    uint32_t pane_height;
    uint64_t refresh_rate;
    float screen_size_inch;
    uint16_t flags;
    uint16_t reserved0;
    uint32_t reserved1[3];
} SceVideoOutResolutionStatus;

typedef int (*vo_res_fn_t)(int32_t handle, SceVideoOutResolutionStatus *status);

/* Shared mount state codes (identical in ps5-sysprobe-mcp and ps5-title-mcp). */
#define PS5_MOUNT_UNMOUNTED      0
#define PS5_MOUNT_MOUNTED        1
#define PS5_MOUNT_CAPACITY_ERROR 2
#define PS5_MOUNT_STAT_ERROR     3

/* Diagnostic stage codes for on-demand libSceVideoOut probing (1A). */
#define PS5_VO_STAGE_OK          0
#define PS5_VO_STAGE_MODULE_LOAD 1
#define PS5_VO_STAGE_SYMBOL      2
#define PS5_VO_STAGE_OPEN        3
#define PS5_VO_STAGE_QUERY       4

typedef struct {
    int32_t mounted;
    int32_t state;
    int32_t error_errno;
    uint64_t total_bytes;
    uint64_t free_bytes;
} Ps5StorageStat;

typedef struct {
    int32_t available;
    int32_t stage;
    int32_t error_code;
    int32_t loaded_on_demand;
    uint32_t width;
    uint32_t height;
    uint32_t refresh_hz;
    uint32_t flags;
} Ps5VideoMode;

int32_t ps5_sysprobe_cpu_temp(void) {
    temp_fn_t fn = (temp_fn_t)dlsym(RTLD_DEFAULT, "sceKernelGetCpuTemperature");
    if (!fn) return -1;
    int t = -1;
    return fn(&t) == 0 ? (int32_t)t : -1;
}

int32_t ps5_sysprobe_soc_temp(void) {
    temp_fn_t fn = (temp_fn_t)dlsym(RTLD_DEFAULT, "sceKernelGetSocSensorTemperature");
    if (!fn) return -1;
    int t = -1;
    return fn(&t) == 0 ? (int32_t)t : -1;
}

uint32_t ps5_sysprobe_cpu_count(void) {
    int ncpu = 0;
    size_t sz = sizeof(ncpu);
    if (sysctlbyname("hw.ncpu", &ncpu, &sz, NULL, 0) == 0 && ncpu > 0) {
        return (uint32_t)ncpu;
    }
    return 16;
}

uint64_t ps5_sysprobe_uptime_sec(void) {
    struct timeval bt;
    size_t sz = sizeof(bt);
    int mib[2] = {CTL_KERN, KERN_BOOTTIME};
    if (sysctl(mib, 2, &bt, &sz, NULL, 0) == 0) {
        struct timeval now;
        if (gettimeofday(&now, NULL) == 0 && now.tv_sec >= bt.tv_sec) {
            return (uint64_t)(now.tv_sec - bt.tv_sec);
        }
    }
    return 0;
}

int32_t ps5_sysprobe_pid(void) {
    return (int32_t)getpid();
}

uint32_t ps5_sysprobe_uid(void) {
    return (uint32_t)getuid();
}

uint32_t ps5_sysprobe_osrelease(char *buf, uint32_t cap) {
    if (!buf || cap == 0) return 0;
    size_t sz = (size_t)(cap - 1);
    if (sysctlbyname("kern.osrelease", buf, &sz, NULL, 0) == 0) {
        buf[sz < cap ? sz : cap - 1] = '\0';
        return (uint32_t)strlen(buf);
    }
    snprintf(buf, cap, "Prospero-FreeBSD");
    return (uint32_t)strlen(buf);
}

static int is_usb_mount_path(const char *path) {
    return strcmp(path, "/mnt/usb0") == 0 ||
           strcmp(path, "/mnt/usb1") == 0 ||
           strcmp(path, "/mnt/usb2") == 0 ||
           strcmp(path, "/mnt/usb3") == 0;
}

void ps5_sysprobe_probe_mount_with_parent(
    const char *parent_dir,
    const char *path,
    int32_t require_distinct_dev,
    Ps5StorageStat *out
) {
    memset(out, 0, sizeof(*out));
    if (!path || !path[0]) {
        out->state = PS5_MOUNT_STAT_ERROR;
        out->error_errno = EINVAL;
        return;
    }

    struct stat target_st;
    if (stat(path, &target_st) != 0) {
        out->state = PS5_MOUNT_STAT_ERROR;
        out->error_errno = errno != 0 ? errno : EIO;
        return;
    }
    if (!S_ISDIR(target_st.st_mode)) {
        out->state = PS5_MOUNT_STAT_ERROR;
        out->error_errno = ENOTDIR;
        return;
    }

    if (require_distinct_dev) {
        if (!parent_dir || !parent_dir[0]) {
            out->state = PS5_MOUNT_STAT_ERROR;
            out->error_errno = EINVAL;
            return;
        }
        struct stat parent_st;
        if (stat(parent_dir, &parent_st) != 0) {
            out->state = PS5_MOUNT_STAT_ERROR;
            out->error_errno = errno != 0 ? errno : EIO;
            return;
        }
        if (target_st.st_dev == parent_st.st_dev) {
            out->mounted = 0;
            out->state = PS5_MOUNT_UNMOUNTED;
            out->error_errno = 0;
            return;
        }
    }

    out->mounted = 1;
    struct statvfs vfs;
    if (statvfs(path, &vfs) != 0) {
        out->state = PS5_MOUNT_CAPACITY_ERROR;
        out->error_errno = errno != 0 ? errno : EIO;
        return;
    }
    uint64_t bsz = vfs.f_frsize > 0 ? (uint64_t)vfs.f_frsize : (uint64_t)vfs.f_bsize;
    if (bsz == 0) {
        out->state = PS5_MOUNT_CAPACITY_ERROR;
        out->error_errno = EIO;
        return;
    }
    out->state = PS5_MOUNT_MOUNTED;
    out->error_errno = 0;
    out->total_bytes = (uint64_t)vfs.f_blocks * bsz;
    out->free_bytes = (uint64_t)vfs.f_bavail * bsz;
}

void ps5_sysprobe_statvfs(const char *path, Ps5StorageStat *out) {
    if (!path) {
        memset(out, 0, sizeof(*out));
        out->state = PS5_MOUNT_STAT_ERROR;
        out->error_errno = EINVAL;
        return;
    }
    int is_usb = is_usb_mount_path(path);
    ps5_sysprobe_probe_mount_with_parent(is_usb ? "/mnt" : NULL, path, is_usb, out);
}

/*
 * On-demand VideoOut resolution probe using PS5_PayloadSDK's crt/rtld_sprx.c
 * (dlopen knows libSceVideoOut.sprx -> 0x80000022 and tracks unload_on_close so
 * dlclose ONLY unloads if this component loaded it).
 * Resolves strictly within libSceVideoOut.sprx and preserves exact stage & native rc.
 */
void ps5_sysprobe_video_mode(Ps5VideoMode *out) {
    memset(out, 0, sizeof(*out));

    uint32_t existing_handle = 0;
    int already_loaded =
        (kernel_dynlib_handle(-1, "libSceVideoOut.sprx", &existing_handle) == 0 &&
         existing_handle != 0);
    out->loaded_on_demand = already_loaded ? 0 : 1;

    void *mod = dlopen("libSceVideoOut.sprx", RTLD_LAZY);
    if (!mod) {
        out->stage = PS5_VO_STAGE_MODULE_LOAD;
        out->error_code = -ENOENT;
        return;
    }

    vo_open_t fn_open = (vo_open_t)dlsym(mod, "sceVideoOutOpen");
    vo_close_t fn_close = (vo_close_t)dlsym(mod, "sceVideoOutClose");
    vo_res_fn_t fn_res = (vo_res_fn_t)dlsym(mod, "sceVideoOutGetResolutionStatus");
    if (!fn_open || !fn_close || !fn_res) {
        dlclose(mod);
        out->stage = PS5_VO_STAGE_SYMBOL;
        out->error_code = -ENOSYS;
        return;
    }

    int32_t handle = fn_open(0xFF, 0, 0, NULL);
    if (handle < 0) {
        dlclose(mod);
        out->stage = PS5_VO_STAGE_OPEN;
        out->error_code = handle;
        return;
    }

    SceVideoOutResolutionStatus st;
    memset(&st, 0, sizeof(st));
    int rc = fn_res(handle, &st);
    fn_close(handle);
    dlclose(mod);

    if (rc != 0) {
        out->stage = PS5_VO_STAGE_QUERY;
        out->error_code = rc;
        return;
    }

    out->available = 1;
    out->stage = PS5_VO_STAGE_OK;
    out->error_code = 0;
    out->width = st.full_width;
    out->height = st.full_height;
    out->flags = (uint32_t)st.flags;
    switch (st.refresh_rate) {
        case 1: out->refresh_hz = 24; break;
        case 2: out->refresh_hz = 50; break;
        case 3: out->refresh_hz = 60; break;
        case 6: out->refresh_hz = 120; break;
        default: out->refresh_hz = (uint32_t)st.refresh_rate; break;
    }
}

/*
 * Side-effect-free inspection: checks ONLY already-loaded modules in this
 * process without calling dlopen/sceSysmoduleLoadModuleInternal.
 */
int32_t ps5_sysprobe_is_module_loaded(const char *soname, const char *sym_name) {
    if (soname && soname[0]) {
        uint32_t h = 0;
        if (kernel_dynlib_handle(-1, soname, &h) == 0 && h != 0) {
            return 1;
        }
    }
    if (sym_name && sym_name[0]) {
        return dlsym(RTLD_DEFAULT, sym_name) != NULL ? 1 : 0;
    }
    return 0;
}

uint32_t ps5_sysprobe_proc_count(void) {
    int mib[3] = {CTL_KERN, KERN_PROC, KERN_PROC_PROC};
    size_t sz = 0;
    if (sysctl(mib, 3, NULL, &sz, NULL, 0) != 0 || sz == 0) {
        return 0;
    }
    return (uint32_t)(sz / sizeof(struct kinfo_proc));
}
