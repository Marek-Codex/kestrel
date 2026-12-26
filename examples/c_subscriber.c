/*
 * Minimal C99 example reading Kestrel tracking frames from lock-free shared memory.
 * Compile with MSVC:
 *   cl /I..\include c_subscriber.c /link ..\lib\kestrel.dll.lib
 */
#include "kestrel.h"
#include <stdio.h>
#include <windows.h>

int main(void) {
    printf("Kestrel SDK v%s\n", kestrel_version());
    KestrelSubscriber *sub = kestrel_subscriber_create(NULL);
    if (!sub) {
        fprintf(stderr, "Failed to create subscriber\n");
        return 1;
    }

    KestrelFrame frame = {0};
    for (int i = 0; i < 600; ++i) {
        int32_t st = kestrel_subscriber_poll(sub, &frame);
        if (st == KESTREL_POLL_UPDATED) {
            int blink_locked = (frame.flags & KESTREL_FLAG_BLINK_LOCKED) != 0;
            printf("f=%llu fps=%.1f head=(%+.1f,%+.1f,%+.1f) jaw=%.2f vrmA=%.2f blinkLock=%d\n",
                   (unsigned long long)frame.frame_number,
                   frame.fps,
                   frame.head_euler_deg[0],
                   frame.head_euler_deg[1],
                   frame.head_euler_deg[2],
                   frame.arkit[17],
                   frame.vrm[0],
                   blink_locked);
        } else if (st == KESTREL_POLL_DISCONNECTED) {
            printf("Waiting for Kestrel Studio...\n");
            Sleep(250);
        }
        Sleep(16);
    }

    kestrel_subscriber_destroy(sub);
    return 0;
}
