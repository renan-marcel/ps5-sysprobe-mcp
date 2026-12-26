/*
 * ps5-sysprobed: PS5 hardware, storage, VideoOut & module probe C shim.
 *
 * SPDX-License-Identifier: GPL-3.0-only
 */

#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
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

typedef struct {
    int32_t mounted;
    uint64_t total_bytes;
    uint64_t free_bytes;
} Ps5StorageStat;

typedef struct {
    int32_t available;
    int32_t error_code;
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

void ps5_sysprobe_statvfs(const char *path, Ps5StorageStat *out) {
    memset(out, 0, sizeof(*out));
    if (!path) return;
    struct statvfs st;
    if (statvfs(path, &st) == 0 && st.f_blocks > 0) {
        uint64_t bsz = st.f_frsize > 0 ? (uint64_t)st.f_frsize : (uint64_t)st.f_bsize;
        out->mounted = 1;
        out->total_bytes = (uint64_t)st.f_blocks * bsz;
        out->free_bytes = (uint64_t)st.f_bavail * bsz;
    }
}

void ps5_sysprobe_video_mode(Ps5VideoMode *out) {
    memset(out, 0, sizeof(*out));
    vo_open_t fn_open = (vo_open_t)dlsym(RTLD_DEFAULT, "sceVideoOutOpen");
    vo_close_t fn_close = (vo_close_t)dlsym(RTLD_DEFAULT, "sceVideoOutClose");
    vo_res_fn_t fn_res = (vo_res_fn_t)dlsym(RTLD_DEFAULT, "sceVideoOutGetResolutionStatus");
    if (!fn_open || !fn_close || !fn_res) {
        out->error_code = -1;
        return;
    }
    int32_t handle = fn_open(0xFF, 0, 0, NULL);
    if (handle < 0) {
        out->error_code = handle;
        return;
    }
    SceVideoOutResolutionStatus st;
    memset(&st, 0, sizeof(st));
    int rc = fn_res(handle, &st);
    fn_close(handle);
    if (rc != 0) {
        out->error_code = rc;
        return;
    }
    out->available = 1;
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

int32_t ps5_sysprobe_has_sym(const char *sym_name) {
    if (!sym_name) return 0;
    return dlsym(RTLD_DEFAULT, sym_name) != NULL ? 1 : 0;
}

uint32_t ps5_sysprobe_proc_count(void) {
    int mib[3] = {CTL_KERN, KERN_PROC, KERN_PROC_PROC};
    size_t sz = 0;
    if (sysctl(mib, 3, NULL, &sz, NULL, 0) != 0 || sz == 0) {
        return 0;
    }
    return (uint32_t)(sz / sizeof(struct kinfo_proc));
}
