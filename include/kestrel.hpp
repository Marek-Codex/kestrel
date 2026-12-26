/*
 * Kestrel v1.2.1 — Header-only RAII C++17 wrapper over kestrel.h.
 * Copyright (c) 2026 MarekCodex (Plexus Forge) — MIT License.
 */
#pragma once

#include "kestrel.h"
#include <string>

namespace kestrel {

class Subscriber {
public:
    explicit Subscriber(const char *channel = nullptr) : ptr_(kestrel_subscriber_create(channel)) {}
    ~Subscriber() { kestrel_subscriber_destroy(ptr_); }
    Subscriber(const Subscriber &) = delete;
    Subscriber &operator=(const Subscriber &) = delete;

    int32_t poll(KestrelFrame &out) { return ptr_ ? kestrel_subscriber_poll(ptr_, &out) : KESTREL_POLL_DISCONNECTED; }

private:
    KestrelSubscriber *ptr_ = nullptr;
};

class Publisher {
public:
    explicit Publisher(const char *channel = nullptr) : ptr_(kestrel_publisher_create(channel)) {}
    ~Publisher() { kestrel_publisher_destroy(ptr_); }
    Publisher(const Publisher &) = delete;
    Publisher &operator=(const Publisher &) = delete;

    bool submit(const KestrelFrame &frame) {
        return ptr_ && kestrel_publisher_submit(ptr_, &frame) != 0;
    }

private:
    KestrelPublisher *ptr_ = nullptr;
};

class SignalProcessor {
public:
    SignalProcessor() : ptr_(kestrel_signal_create()) {}
    ~SignalProcessor() { kestrel_signal_destroy(ptr_); }
    SignalProcessor(const SignalProcessor &) = delete;
    SignalProcessor &operator=(const SignalProcessor &) = delete;

    bool set_config_json(const std::string &json) {
        return ptr_ && kestrel_signal_set_config_json(ptr_, json.c_str()) != 0;
    }
    void recenter() { if (ptr_) kestrel_signal_recenter(ptr_); }
    bool process(const KestrelFrame &raw, float dt_sec, KestrelFrame &out) {
        return ptr_ && kestrel_signal_process(ptr_, &raw, dt_sec, &out) != 0;
    }

private:
    KestrelSignal *ptr_ = nullptr;
};

inline std::string runtime_info_json() {
    char *p = kestrel_runtime_info_json();
    std::string s = p ? p : "{}";
    kestrel_free_string(p);
    return s;
}

} // namespace kestrel
