// The guest owns all roles, sequencing, messages and interpretations of replies.
// The host supplies two ordered statuses and verifies each recipient and reply.
#include <stdint.h>

// Separate binaries keep a text-only installation from asking its reviewer
// to read a repository on the strength of the supplied document alone.
#if GIT_REFERENCE
#define APPROVAL "Approved for reference"
#define REVIEW "Review the referenced Git tree change from base to commit in your authorized " \
               "local repository. Verify the reference digest and inspect the objects. " \
               "Use code 1 only after review or 2 for changes or unavailable objects."
#define SUBJECT "Git change"
#else
#define APPROVAL "Approved for sent copy"
#define REVIEW "Review only the included text. Use code 1 to approve this copy or 2 to request changes."
#define SUBJECT "text"
#endif

enum Event { INIT = 0, RECEIPT = 3, ACTION = 4, SNAPSHOT = 7, REPLY = 8, CHANGED = 9 };
enum Status { WAITING, IDLE, BUSY, OFFLINE };
enum Stage { FIRST, REVISION, SECOND };
enum Progress { NEW, PENDING, SUBMITTED, APPROVED, CHANGES, REFUSED, UNKNOWN, UNSUPPORTED, STALE };

typedef struct {
    uint32_t reviewer, producer;
    uint32_t stage, progress;
} Desk;

static uint32_t le32(const uint8_t *p) {
    return p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

static int restore(Desk *desk, const uint8_t *state) {
    desk->reviewer = state[2] - '0';
    desk->producer = state[3] - '0';
    desk->stage = state[4] - '0';
    desk->progress = state[5] - '0';
    // Past outcomes are implicit. Only a request for changes reaches REVISION,
    // and only the producer's ready reply reaches SECOND.
    // An approval in format 01 did not require a comparison.
    return state[0] == '0' && state[1] == '2' &&
           desk->reviewer <= OFFLINE && desk->producer <= OFFLINE &&
           (desk->reviewer == WAITING) == (desk->producer == WAITING) &&
           desk->stage <= SECOND && desk->progress <= STALE &&
           !(desk->stage == FIRST && desk->progress == CHANGES) &&
           !(desk->stage == REVISION && (desk->progress == APPROVED || desk->progress == STALE));
}

static int ready(const Desk *desk) {
    return desk->reviewer == IDLE && desk->producer == IDLE &&
           (desk->progress == NEW || desk->progress == STALE);
}

static int advance(Desk *desk, uint32_t event, uint32_t value, const uint8_t *tail) {
    switch (event) {
    case SNAPSHOT:
        desk->reviewer = tail[0];
        desk->producer = tail[1];
        return value == 2 && desk->reviewer >= IDLE && desk->reviewer <= OFFLINE &&
               desk->producer >= IDLE && desk->producer <= OFFLINE;
    case ACTION:
        if (!ready(desk) || value != desk->stage + 1)
            return 0;
        desk->progress = PENDING;
        return 1;
    case RECEIPT:
        if (desk->progress != PENDING || value < 1 || value > 3)
            return 0;
        desk->progress = value == 1 ? SUBMITTED : value == 2 ? REFUSED : UNKNOWN;
        break;
    case CHANGED:
        if (desk->progress != SUBMITTED || desk->stage == REVISION || value)
            return 0;
        // A new copy needs its own request and confirmation at the same stage.
        desk->progress = STALE;
        break;
    case REPLY:
        if (desk->progress != SUBMITTED || !value || value > 65535)
            return 0;
        if ((desk->stage == FIRST && value == 2) || (desk->stage == REVISION && value == 1)) {
            ++desk->stage;
            desk->progress = NEW;
        } else {
            desk->progress = value == 1 ? APPROVED : value == 2 ? CHANGES : UNSUPPORTED;
        }
        break;
    default:
        return 0;
    }
    // Never use pre-delivery or pre-reply statuses to offer another action.
    desk->reviewer = desk->producer = WAITING;
    return 1;
}

typedef struct {
    char *data;
    uint32_t length, capacity;
} Output;

static void append(Output *out, const char *text) {
    for (; *text; ++text) {
        if (out->length < out->capacity)
            out->data[out->length] = *text;
        ++out->length;
    }
}

static void row(Output *out, const char *label, const char *value) {
    append(out, "{\"label\":\"");
    append(out, label);
    append(out, "\",\"value\":\"");
    append(out, value);
    append(out, "\"}");
}

static void view(Output *out, const Desk *desk, int page) {
    static const char *const statuses[] = {"Waiting", "Idle", "Busy", "Offline"};
    static const char *const results[] = {"Not requested", "Awaiting confirmation", "Awaiting result",
        APPROVAL, "Changes requested", "Refused", "Unknown", "Unsupported reply", "Changed"};
    static const char *const actions[] = {
        "{\"id\":1,\"label\":\"Request review\"}",
        "{\"id\":2,\"label\":\"Request changes\"}",
        "{\"id\":3,\"label\":\"Request another review\"}"
    };
    append(out, "{\"title\":\"Revision desk\",\"rows\":[");
    row(out, "Reviewer", statuses[desk->reviewer]);
    append(out, ",");
    row(out, "Producer", statuses[desk->producer]);
    append(out, ",");
    row(out, "First review", desk->stage == FIRST ? results[desk->progress] : "Changes requested");
    append(out, ",");
    const char *revision = desk->progress == CHANGES ? "Blocked" :
                           desk->progress == SUBMITTED ? "Awaiting reply" : results[desk->progress];
    row(out, "Revision", desk->stage == FIRST ? results[NEW] : desk->stage == SECOND ? "Ready" : revision);
    append(out, ",");
    row(out, "Second review", desk->stage == SECOND ? results[desk->progress] : results[NEW]);
    append(out, "],\"actions\":[");
    if (page && ready(desk))
        append(out, actions[desk->stage]);
    append(out, "]}");
}

int zerus_step_v1(const uint8_t *input, uint32_t length, char *out, uint32_t capacity) {
    if (length < 16)
        return 0;
    uint32_t size = le32(input), event = le32(input + 4), value = le32(input + 8);
    Desk desk = {0};
    if (event == INIT) {
        if (length != 16 || size || value)
            return 0;
    } else if (size != 6 || length != 16 + size + (event == SNAPSHOT ? 2 : 0) ||
               !restore(&desk, input + 16) || !advance(&desk, event, value, input + 16 + size)) {
        return 0;
    }

    Output output = {out, 0, capacity};
    const char state[] = {'0', '2', '0' + desk.reviewer, '0' + desk.producer,
                          '0' + desk.stage, '0' + desk.progress, 0};
    append(&output, "{\"state\":\"");
    append(&output, state);
    append(&output, "\",\"wakeMs\":null,\"page\":");
    view(&output, &desk, 1);
    append(&output, ",\"tab\":");
    view(&output, &desk, 0);
    append(&output, ",\"intent\":");
    if (event != ACTION) {
        append(&output, "null");
    } else if (desk.stage == REVISION) {
        append(&output, "{\"kind\":\"send\",\"recipient\":\"secondary\",\"text\":\"Revise the " SUBJECT " "
                        "using the feedback I shared. Use code 1 when ready or 2 if blocked.\"}");
    } else {
        append(&output, "{\"kind\":\"send\",\"recipient\":\"primary\",\"compare\":1,"
                        "\"text\":\"" REVIEW "\"}");
    }
    append(&output, "}");
    return output.length <= capacity ? (int)output.length : 0;
}
