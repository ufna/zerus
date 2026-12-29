/* Measure the host's FSEvents delay independently of Zerus, SQLite and the GUI. */
#include <CoreServices/CoreServices.h>
#include <dispatch/dispatch.h>
#include <fcntl.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

enum { pairs = 12 };
static _Atomic uint64_t arrived[2 * pairs];
static atomic_bool lost;
static char root[] = "/private/tmp/zerus-events.XXXXXXXX";

static uint64_t now(void) {
    return clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW);
}

static void receive(ConstFSEventStreamRef stream, void *ctx, size_t count, void *paths,
                    const FSEventStreamEventFlags flags[], const FSEventStreamEventId ids[]) {
    (void)stream;
    (void)ctx;
    (void)ids;
    const char **rows = paths;
    for (size_t i = 0; i < count; ++i) {
        if (flags[i] & (kFSEventStreamEventFlagMustScanSubDirs | kFSEventStreamEventFlagUserDropped |
                        kFSEventStreamEventFlagKernelDropped | kFSEventStreamEventFlagEventIdsWrapped |
                        kFSEventStreamEventFlagRootChanged | kFSEventStreamEventFlagMount |
                        kFSEventStreamEventFlagUnmount)) lost = true;
        const char *leaf = strrchr(rows[i], '/');
        unsigned slot;
        if (leaf && sscanf(leaf, "/sample-%u", &slot) == 1 && slot < 2 * pairs && !arrived[slot])
            arrived[slot] = now();
    }
}

static void cleanup(void) {
    unlink("pending");
    for (unsigned i = 0; i < 2 * pairs; ++i) {
        char name[32];
        snprintf(name, sizeof(name), "sample-%u", i);
        unlink(name);
    }
    chdir("/");
    rmdir(root);
}

static void signal_file(unsigned slot) {
    char name[32];
    snprintf(name, sizeof(name), "sample-%u", slot);
    int fd = open("pending", O_CREAT | O_EXCL | O_WRONLY, 0600);
    if (fd < 0 || close(fd) || rename("pending", name)) exit(2);
}

int main(void) {
    if (!mkdtemp(root) || chdir(root)) return 2;
    atexit(cleanup);
    CFStringRef path = CFStringCreateWithCString(NULL, root, kCFStringEncodingUTF8);
    CFArrayRef paths = CFArrayCreate(NULL, (const void **)&path, 1, &kCFTypeArrayCallBacks);
    FSEventStreamRef stream = FSEventStreamCreate(NULL, receive, NULL, paths,
        kFSEventStreamEventIdSinceNow, 0.005, kFSEventStreamCreateFlagFileEvents |
        kFSEventStreamCreateFlagWatchRoot | kFSEventStreamCreateFlagNoDefer);
    CFRelease(paths);
    CFRelease(path);
    if (!stream) return 2;
    dispatch_queue_t queue = dispatch_queue_create("bench.delivery", NULL);
    FSEventStreamSetDispatchQueue(stream, queue);
    if (!FSEventStreamStart(stream)) return 2;
    usleep(300000);
    puts("submit_ms,first_ms,second_ms");
    int result = 0;
    for (unsigned i = 0; i < 2 * pairs; i += 2) {
        uint64_t start = now();
        signal_file(i);
        FSEventStreamFlushSync(stream);
        signal_file(i + 1);
        FSEventStreamFlushSync(stream);
        uint64_t submitted = now();
        while ((!arrived[i] || !arrived[i + 1]) && !lost && now() - start < 8000000000ULL)
            usleep(3000);
        if (lost || !arrived[i] || !arrived[i + 1]) {
            fputs(lost ? "Native stream lost events\n" : "Delivery timed out\n", stderr);
            result = 1;
            break;
        }
        printf("%.1f,%.1f,%.1f\n", (submitted - start) / 1e6,
               (arrived[i] - start) / 1e6, (arrived[i + 1] - start) / 1e6);
        fflush(stdout);
        usleep(50000);
    }
    FSEventStreamStop(stream);
    FSEventStreamInvalidate(stream);
    FSEventStreamRelease(stream);
    dispatch_release(queue);
    return result;
}
