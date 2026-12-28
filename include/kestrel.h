/*
 * Kestrel v1.6.0 — Stable C99 ABI Header (kestrel.dll)
 * Native face, hand, and pose tracking IPC + Anti-Jank Signal Core for Windows.
 *
 * Copyright (c) 2026 MarekCodex (Plexus Forge) — MIT License.
 */
#pragma once

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define KESTREL_PROTO_VERSION 1u
#define KESTREL_MAGIC 0x5254534Bu

#define KESTREL_FLAG_FACE_VALID       (1u << 0)
#define KESTREL_FLAG_LEFT_HAND_VALID  (1u << 1)
#define KESTREL_FLAG_RIGHT_HAND_VALID (1u << 2)
#define KESTREL_FLAG_POSE_VALID       (1u << 3)
#define KESTREL_FLAG_CALIBRATED       (1u << 4)
#define KESTREL_FLAG_BLINK_LOCKED     (1u << 5)
#define KESTREL_FLAG_GNM_ENGINE       (1u << 6)
#define KESTREL_FLAG_TRACKING_DEGRADED (1u << 7)
#define KESTREL_FLAG_AUDIO_LIPS       (1u << 8)
#define KESTREL_FLAG_FROZEN           (1u << 9)
#define KESTREL_FLAG_MIRRORED         (1u << 10)

#define KESTREL_ARKIT_COUNT  52
#define KESTREL_OPENXR_COUNT 68
#define KESTREL_VRM_COUNT    11
#define KESTREL_HAND_COUNT   21
#define KESTREL_POSE_COUNT   11

#define KESTREL_POLL_DISCONNECTED 0
#define KESTREL_POLL_NO_NEW_FRAME 1
#define KESTREL_POLL_UPDATED      2

typedef struct KestrelFrame {
    uint32_t version;
    uint32_t flags;
    uint64_t frame_number;
    uint64_t timestamp_ns;
    float confidence;
    float inference_ms;
    float fps;
    uint32_t reserved0;
    float head_pos[3];
    float head_quat[4];
    float head_euler_deg[3];
    float left_eye_euler_deg[2];
    float right_eye_euler_deg[2];
    float arkit[KESTREL_ARKIT_COUNT];
    float openxr[KESTREL_OPENXR_COUNT];
    float vrm[KESTREL_VRM_COUNT];
    float left_hand[KESTREL_HAND_COUNT][3];
    float right_hand[KESTREL_HAND_COUNT][3];
    float pose_upper[KESTREL_POSE_COUNT][3];
} KestrelFrame;

typedef struct KestrelSubscriber KestrelSubscriber;
typedef struct KestrelPublisher KestrelPublisher;
typedef struct KestrelSignal KestrelSignal;

const char *kestrel_version(void);
uint64_t kestrel_now_ns(void);
const char *kestrel_arkit_name(uint32_t index);
const char *kestrel_openxr_name(uint32_t index);
const char *kestrel_vrm_name(uint32_t index);
void kestrel_free_string(char *ptr);

/* Lock-free double-buffered Seqlock shared memory IPC */
KestrelSubscriber *kestrel_subscriber_create(const char *channel_utf8_or_null);
int32_t kestrel_subscriber_poll(KestrelSubscriber *sub, KestrelFrame *out_frame);
void kestrel_subscriber_destroy(KestrelSubscriber *sub);

KestrelPublisher *kestrel_publisher_create(const char *channel_utf8_or_null);
int32_t kestrel_publisher_submit(KestrelPublisher *pub, const KestrelFrame *frame);
void kestrel_publisher_destroy(KestrelPublisher *pub);

/* Standalone Anti-Jank Signal Processor (embed directly in Warudo / Unity / Unreal / custom trackers) */
KestrelSignal *kestrel_signal_create(void);
int32_t kestrel_signal_set_config_json(KestrelSignal *sig, const char *json_utf8);
void kestrel_signal_recenter(KestrelSignal *sig);
int32_t kestrel_signal_process(KestrelSignal *sig, const KestrelFrame *raw_frame, float dt_sec, KestrelFrame *out_frame);
void kestrel_signal_destroy(KestrelSignal *sig);

/* Device & ONNX Runtime DirectML discovery */
char *kestrel_list_cameras_json(void);
char *kestrel_runtime_info_json(void);

#ifdef __cplusplus
}
#endif
