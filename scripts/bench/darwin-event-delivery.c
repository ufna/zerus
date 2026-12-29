/* Measure the host's FSEvents delay independently of Zerus, SQLite and the GUI. */
#include <CoreServices/CoreServices.h>
#include <dispatch/dispatch.h>
#include <fcntl.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/event.h>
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
    int q = kqueue(), fd = open(".", O_EVTONLY | O_CLOEXEC);
    if (q < 0 || fd < 0) return 2;
    struct kevent item;
    EV_SET(&item, fd, EVFILT_VNODE, EV_ADD | EV_CLEAR, NOTE_WRITE, 0, NULL);
    if (kevent(q, &item, 1, NULL, 0, NULL)) return 2;
    const struct timespec poll = {0, 0};
    puts("submit_ms,first_ms,second_ms,directory_ms");
    int result = 0;
    for (unsigned i = 0; i < 2 * pairs; i += 2) {
        // Clear the previous pair's second write. A directory event may
        // describe creation of pending, the rename or both. It has no path.
        if (kevent(q, NULL, 0, &item, 1, &poll) < 0) return 2;
        uint64_t start = now();
        signal_file(i);
        int ready = kevent(q, NULL, 0, &item, 1, &poll);
        if (ready < 0 || (ready && (item.flags & EV_ERROR))) return 2;
        double directory = ready && (item.fflags & NOTE_WRITE) ? (now() - start) / 1e6 : -1.;
        FSEventStreamFlushSync(stream);
        signal_file(i + 1);
        FSEventStreamFlushSync(stream);
        uint64_t submitted = now();
        while ((!arrived[i] || !arrived[i + 1]) && !lost && now() - start < 8000000000ULL)
            usleep(3000);
        uint64_t first = arrived[i], second = arrived[i + 1];
        printf("%.2f,%.2f,%.2f,%.2f\n", (submitted - start) / 1e6,
               first ? (first - start) / 1e6 : -1., second ? (second - start) / 1e6 : -1.,
               directory);
        fflush(stdout);
        if (lost || !first || !second) {
            fputs(lost ? "Native stream lost events\n" : "Delivery timed out\n", stderr);
            result = 1;
            break;
        }
        usleep(50000);
    }
    close(fd);
    close(q);
    FSEventStreamStop(stream);
    FSEventStreamInvalidate(stream);
    FSEventStreamRelease(stream);
    dispatch_release(queue);
    return result;
}
