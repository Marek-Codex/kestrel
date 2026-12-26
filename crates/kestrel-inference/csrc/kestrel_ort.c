/*
 * Dynamic ONNX Runtime C API v17 + DirectML Execution Provider bridge for Kestrel.
 * Loads onnxruntime.dll at runtime via LoadLibraryW (zero hard DLL import dependency).
 */

#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "onnxruntime_c_api.h"

typedef const OrtApiBase *(ORT_API_CALL *FnOrtGetApiBase)(void);
typedef OrtStatus *(ORT_API_CALL *FnAppendDml)(OrtSessionOptions *options, int device_id);

static HMODULE g_ort_mod = NULL;
static const OrtApi *g_ort = NULL;
static FnAppendDml g_append_dml = NULL;
static char g_loaded_path[512] = {0};
static char g_ort_version[64] = {0};
static int g_dml_available = 0;

static void copy_str(char *dst, size_t cap, const char *src)
{
    if (!dst || cap == 0)
        return;
    if (!src) {
        dst[0] = '\0';
        return;
    }
    strncpy(dst, src, cap - 1);
    dst[cap - 1] = '\0';
}

static int try_load_path(const wchar_t *wpath, const char *utf8_label)
{
    HMODULE m = LoadLibraryW(wpath);
    if (!m)
        return 0;
    FnOrtGetApiBase get_base = (FnOrtGetApiBase)(void *)GetProcAddress(m, "OrtGetApiBase");
    if (!get_base) {
        FreeLibrary(m);
        return 0;
    }
    const OrtApiBase *base = get_base();
    if (!base) {
        FreeLibrary(m);
        return 0;
    }
    const OrtApi *api = base->GetApi(ORT_API_VERSION);
    if (!api) {
        FreeLibrary(m);
        return 0;
    }
    g_ort_mod = m;
    g_ort = api;
    g_append_dml =
        (FnAppendDml)(void *)GetProcAddress(m, "OrtSessionOptionsAppendExecutionProvider_DML");
    g_dml_available = (g_append_dml != NULL) ? 1 : 0;
    copy_str(g_loaded_path, sizeof(g_loaded_path), utf8_label);
    const char *ver = base->GetVersionString ? base->GetVersionString() : "unknown";
    copy_str(g_ort_version, sizeof(g_ort_version), ver);
    return 1;
}

int kestrel_ort_init(const char *override_utf8_path)
{
    if (g_ort)
        return 1;

    if (override_utf8_path && override_utf8_path[0]) {
        wchar_t wp[MAX_PATH];
        if (MultiByteToWideChar(CP_UTF8, 0, override_utf8_path, -1, wp, MAX_PATH) > 0) {
            if (try_load_path(wp, override_utf8_path))
                return 1;
        }
    }

    /* 1) Executable directory */
    wchar_t exe_path[MAX_PATH];
    if (GetModuleFileNameW(NULL, exe_path, MAX_PATH) > 0) {
        wchar_t *slash = wcsrchr(exe_path, L'\\');
        if (slash) {
            wcscpy(slash + 1, L"onnxruntime.dll");
            char utf8[MAX_PATH * 2];
            WideCharToMultiByte(CP_UTF8, 0, exe_path, -1, utf8, sizeof(utf8), NULL, NULL);
            if (try_load_path(exe_path, utf8))
                return 1;
        }
    }

    /* 2) %LOCALAPPDATA%\PlexusForge\Kestrel\runtime\onnxruntime.dll */
    wchar_t local_app[MAX_PATH];
    DWORD n = GetEnvironmentVariableW(L"LOCALAPPDATA", local_app, MAX_PATH);
    if (n > 0 && n < MAX_PATH - 64) {
        wchar_t rt_path[MAX_PATH];
        _snwprintf(rt_path, MAX_PATH, L"%ls\\PlexusForge\\Kestrel\\runtime\\onnxruntime.dll",
                   local_app);
        rt_path[MAX_PATH - 1] = L'\0';
        char utf8[MAX_PATH * 2];
        WideCharToMultiByte(CP_UTF8, 0, rt_path, -1, utf8, sizeof(utf8), NULL, NULL);
        if (try_load_path(rt_path, utf8))
            return 1;
    }

    /* 3) System onnxruntime.dll */
    if (try_load_path(L"onnxruntime.dll", "onnxruntime.dll (system)"))
        return 1;
    if (try_load_path(L"C:\\Windows\\System32\\onnxruntime.dll",
                      "C:\\Windows\\System32\\onnxruntime.dll"))
        return 1;
    return 0;
}

const char *kestrel_ort_version(void)
{
    return g_ort ? g_ort_version : "";
}

const char *kestrel_ort_loaded_path(void)
{
    return g_ort ? g_loaded_path : "";
}

int kestrel_ort_has_dml(void)
{
    return g_dml_available;
}

typedef struct KestrelOrtSession {
    OrtEnv *env;
    OrtSessionOptions *opts;
    OrtSession *session;
    OrtMemoryInfo *cpu_mem;
    OrtAllocator *allocator;
    int using_dml;
    char input_name[128];
    int64_t input_dims[8];
    size_t input_ndim;
    size_t output_count;
    char output_names[8][128];
    size_t output_static_elems[8];
} KestrelOrtSession;

static void set_err(char *err_buf, size_t err_cap, OrtStatus *st)
{
    if (!err_buf || err_cap == 0)
        return;
    if (!st || !g_ort) {
        err_buf[0] = '\0';
        return;
    }
    const char *msg = g_ort->GetErrorMessage(st);
    copy_str(err_buf, err_cap, msg ? msg : "ONNX Runtime error");
    g_ort->ReleaseStatus(st);
}

KestrelOrtSession *kestrel_ort_session_create(const char *model_utf8_path, int use_dml,
                                              int device_id, char *err_buf, size_t err_cap)
{
    if (!g_ort && !kestrel_ort_init(NULL)) {
        copy_str(err_buf, err_cap, "onnxruntime.dll could not be loaded");
        return NULL;
    }

    wchar_t wmodel[MAX_PATH];
    if (!model_utf8_path ||
        MultiByteToWideChar(CP_UTF8, 0, model_utf8_path, -1, wmodel, MAX_PATH) <= 0) {
        copy_str(err_buf, err_cap, "Invalid model path");
        return NULL;
    }

    KestrelOrtSession *s = (KestrelOrtSession *)calloc(1, sizeof(KestrelOrtSession));
    if (!s)
        return NULL;

    OrtStatus *st = g_ort->CreateEnv(ORT_LOGGING_LEVEL_ERROR, "kestrel", &s->env);
    if (st) {
        set_err(err_buf, err_cap, st);
        free(s);
        return NULL;
    }

    st = g_ort->CreateSessionOptions(&s->opts);
    if (st) {
        set_err(err_buf, err_cap, st);
        g_ort->ReleaseEnv(s->env);
        free(s);
        return NULL;
    }

    (void)g_ort->SetSessionGraphOptimizationLevel(s->opts, ORT_ENABLE_ALL);
    (void)g_ort->SetSessionExecutionMode(s->opts, ORT_SEQUENTIAL);
    (void)g_ort->DisableMemPattern(s->opts);

    if (use_dml && g_append_dml) {
        OrtStatus *dml_st = g_append_dml(s->opts, device_id);
        if (!dml_st) {
            s->using_dml = 1;
        } else {
            g_ort->ReleaseStatus(dml_st);
            s->using_dml = 0;
        }
    }

    st = g_ort->CreateSession(s->env, wmodel, s->opts, &s->session);
    if (st) {
        set_err(err_buf, err_cap, st);
        g_ort->ReleaseSessionOptions(s->opts);
        g_ort->ReleaseEnv(s->env);
        free(s);
        return NULL;
    }

    st = g_ort->CreateCpuMemoryInfo(OrtArenaAllocator, OrtMemTypeDefault, &s->cpu_mem);
    if (st) {
        set_err(err_buf, err_cap, st);
        g_ort->ReleaseSession(s->session);
        g_ort->ReleaseSessionOptions(s->opts);
        g_ort->ReleaseEnv(s->env);
        free(s);
        return NULL;
    }

    (void)g_ort->GetAllocatorWithDefaultOptions(&s->allocator);

    /* Introspect primary input name + dims */
    char *iname = NULL;
    if (!g_ort->SessionGetInputName(s->session, 0, s->allocator, &iname) && iname) {
        copy_str(s->input_name, sizeof(s->input_name), iname);
        (void)g_ort->AllocatorFree(s->allocator, iname);
    }
    OrtTypeInfo *ti = NULL;
    if (!g_ort->SessionGetInputTypeInfo(s->session, 0, &ti) && ti) {
        const OrtTensorTypeAndShapeInfo *tsi = NULL;
        if (!g_ort->CastTypeInfoToTensorInfo(ti, &tsi) && tsi) {
            size_t nd = 0;
            if (!g_ort->GetDimensionsCount(tsi, &nd)) {
                if (nd > 8)
                    nd = 8;
                s->input_ndim = nd;
                (void)g_ort->GetDimensions(tsi, s->input_dims, nd);
            }
        }
        g_ort->ReleaseTypeInfo(ti);
    }

    size_t out_n = 0;
    if (!g_ort->SessionGetOutputCount(s->session, &out_n)) {
        if (out_n > 8)
            out_n = 8;
        s->output_count = out_n;
        for (size_t i = 0; i < out_n; ++i) {
            char *oname = NULL;
            if (!g_ort->SessionGetOutputName(s->session, i, s->allocator, &oname) && oname) {
                copy_str(s->output_names[i], sizeof(s->output_names[i]), oname);
                (void)g_ort->AllocatorFree(s->allocator, oname);
            }
            OrtTypeInfo *oti = NULL;
            if (!g_ort->SessionGetOutputTypeInfo(s->session, i, &oti) && oti) {
                const OrtTensorTypeAndShapeInfo *tsi = NULL;
                if (!g_ort->CastTypeInfoToTensorInfo(oti, &tsi) && tsi) {
                    size_t nd = 0;
                    if (!g_ort->GetDimensionsCount(tsi, &nd)) {
                        if (nd > 8)
                            nd = 8;
                        int64_t odims[8] = {0};
                        if (!g_ort->GetDimensions(tsi, odims, nd)) {
                            size_t elems = 1;
                            for (size_t d = 0; d < nd; ++d) {
                                elems *= (odims[d] > 0) ? (size_t)odims[d] : 1;
                            }
                            s->output_static_elems[i] = elems;
                        }
                    }
                }
                g_ort->ReleaseTypeInfo(oti);
            }
        }
    }

    return s;
}

int kestrel_ort_session_using_dml(const KestrelOrtSession *s)
{
    return s ? s->using_dml : 0;
}

size_t kestrel_ort_session_input_dims(const KestrelOrtSession *s, int64_t *out_dims, size_t max_dims)
{
    if (!s || !out_dims)
        return 0;
    size_t n = s->input_ndim < max_dims ? s->input_ndim : max_dims;
    for (size_t i = 0; i < n; ++i)
        out_dims[i] = s->input_dims[i];
    return n;
}

size_t kestrel_ort_session_output_count(const KestrelOrtSession *s)
{
    return s ? s->output_count : 0;
}

size_t kestrel_ort_session_output_elems(const KestrelOrtSession *s, size_t out_index)
{
    if (!s || out_index >= s->output_count)
        return 0;
    return s->output_static_elems[out_index];
}

/* Runs single float32 input -> single float32 output tensor (flattened copy). */
int kestrel_ort_run_f32(KestrelOrtSession *s, const float *in_data, size_t in_count,
                        const int64_t *in_dims, size_t in_ndim, size_t out_index, float *out_data,
                        size_t out_cap, size_t *out_written, char *err_buf, size_t err_cap)
{
    if (!s || !g_ort || !in_data || !in_dims || !out_data || out_index >= s->output_count) {
        copy_str(err_buf, err_cap, "Invalid ORT run arguments");
        return 0;
    }

    OrtValue *in_tensor = NULL;
    OrtStatus *st = g_ort->CreateTensorWithDataAsOrtValue(
        s->cpu_mem, (void *)in_data, in_count * sizeof(float), in_dims, in_ndim,
        ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT, &in_tensor);
    if (st) {
        set_err(err_buf, err_cap, st);
        return 0;
    }

    const char *in_names[1] = {s->input_name};
    const char *out_names[1] = {s->output_names[out_index]};
    OrtValue *out_tensor = NULL;
    st = g_ort->Run(s->session, NULL, in_names, (const OrtValue *const *)&in_tensor, 1, out_names,
                    1, &out_tensor);
    g_ort->ReleaseValue(in_tensor);
    if (st || !out_tensor) {
        set_err(err_buf, err_cap, st);
        if (out_tensor)
            g_ort->ReleaseValue(out_tensor);
        return 0;
    }

    OrtTensorTypeAndShapeInfo *oti = NULL;
    size_t elem_count = 0;
    st = g_ort->GetTensorTypeAndShape(out_tensor, &oti);
    if (!st && oti) {
        (void)g_ort->GetTensorShapeElementCount(oti, &elem_count);
        g_ort->ReleaseTensorTypeAndShapeInfo(oti);
    }
    if (st) {
        set_err(err_buf, err_cap, st);
        g_ort->ReleaseValue(out_tensor);
        return 0;
    }

    float *raw_out = NULL;
    st = g_ort->GetTensorMutableData(out_tensor, (void **)&raw_out);
    if (st || !raw_out) {
        set_err(err_buf, err_cap, st);
        g_ort->ReleaseValue(out_tensor);
        return 0;
    }

    size_t to_copy = elem_count < out_cap ? elem_count : out_cap;
    memcpy(out_data, raw_out, to_copy * sizeof(float));
    if (out_written)
        *out_written = to_copy;

    g_ort->ReleaseValue(out_tensor);
    return 1;
}

/* Runs single float32 input -> two float32 output tensors in one dispatch. */
int kestrel_ort_run_f32_pair(KestrelOrtSession *s, const float *in_data, size_t in_count,
                             const int64_t *in_dims, size_t in_ndim, size_t out0_index,
                             float *out0_data, size_t out0_cap, size_t *out0_written,
                             size_t out1_index, float *out1_data, size_t out1_cap,
                             size_t *out1_written, char *err_buf, size_t err_cap)
{
    if (!s || !g_ort || !in_data || !in_dims || !out0_data || !out1_data ||
        out0_index >= s->output_count || out1_index >= s->output_count) {
        copy_str(err_buf, err_cap, "Invalid ORT pair run arguments");
        return 0;
    }

    OrtValue *in_tensor = NULL;
    OrtStatus *st = g_ort->CreateTensorWithDataAsOrtValue(
        s->cpu_mem, (void *)in_data, in_count * sizeof(float), in_dims, in_ndim,
        ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT, &in_tensor);
    if (st) {
        set_err(err_buf, err_cap, st);
        return 0;
    }

    const char *in_names[1] = {s->input_name};
    const char *out_names[2] = {s->output_names[out0_index], s->output_names[out1_index]};
    OrtValue *out_tensors[2] = {NULL, NULL};
    st = g_ort->Run(s->session, NULL, in_names, (const OrtValue *const *)&in_tensor, 1, out_names,
                    2, out_tensors);
    g_ort->ReleaseValue(in_tensor);
    if (st || !out_tensors[0] || !out_tensors[1]) {
        set_err(err_buf, err_cap, st);
        if (out_tensors[0])
            g_ort->ReleaseValue(out_tensors[0]);
        if (out_tensors[1])
            g_ort->ReleaseValue(out_tensors[1]);
        return 0;
    }

    float *dsts[2] = {out0_data, out1_data};
    size_t caps[2] = {out0_cap, out1_cap};
    size_t *writtens[2] = {out0_written, out1_written};
    int ok = 1;
    for (int k = 0; k < 2; ++k) {
        OrtTensorTypeAndShapeInfo *oti = NULL;
        size_t elem_count = 0;
        st = g_ort->GetTensorTypeAndShape(out_tensors[k], &oti);
        if (!st && oti) {
            (void)g_ort->GetTensorShapeElementCount(oti, &elem_count);
            g_ort->ReleaseTensorTypeAndShapeInfo(oti);
        }
        if (st) {
            set_err(err_buf, err_cap, st);
            ok = 0;
            break;
        }
        float *raw_out = NULL;
        st = g_ort->GetTensorMutableData(out_tensors[k], (void **)&raw_out);
        if (st || !raw_out) {
            set_err(err_buf, err_cap, st);
            ok = 0;
            break;
        }
        size_t to_copy = elem_count < caps[k] ? elem_count : caps[k];
        memcpy(dsts[k], raw_out, to_copy * sizeof(float));
        if (writtens[k])
            *writtens[k] = to_copy;
    }

    g_ort->ReleaseValue(out_tensors[0]);
    g_ort->ReleaseValue(out_tensors[1]);
    return ok;
}

/* Runs single float32 input -> three float32 output tensors in one dispatch. */
int kestrel_ort_run_f32_triple(KestrelOrtSession *s, const float *in_data, size_t in_count,
                               const int64_t *in_dims, size_t in_ndim, size_t out0_index,
                               float *out0_data, size_t out0_cap, size_t *out0_written,
                               size_t out1_index, float *out1_data, size_t out1_cap,
                               size_t *out1_written, size_t out2_index, float *out2_data,
                               size_t out2_cap, size_t *out2_written, char *err_buf, size_t err_cap)
{
    if (!s || !g_ort || !in_data || !in_dims || !out0_data || !out1_data || !out2_data ||
        out0_index >= s->output_count || out1_index >= s->output_count ||
        out2_index >= s->output_count) {
        copy_str(err_buf, err_cap, "Invalid ORT triple run arguments");
        return 0;
    }

    OrtValue *in_tensor = NULL;
    OrtStatus *st = g_ort->CreateTensorWithDataAsOrtValue(
        s->cpu_mem, (void *)in_data, in_count * sizeof(float), in_dims, in_ndim,
        ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT, &in_tensor);
    if (st) {
        set_err(err_buf, err_cap, st);
        return 0;
    }

    const char *in_names[1] = {s->input_name};
    const char *out_names[3] = {s->output_names[out0_index], s->output_names[out1_index],
                                s->output_names[out2_index]};
    OrtValue *out_tensors[3] = {NULL, NULL, NULL};
    st = g_ort->Run(s->session, NULL, in_names, (const OrtValue *const *)&in_tensor, 1, out_names,
                    3, out_tensors);
    g_ort->ReleaseValue(in_tensor);
    if (st || !out_tensors[0] || !out_tensors[1] || !out_tensors[2]) {
        set_err(err_buf, err_cap, st);
        for (int k = 0; k < 3; ++k) {
            if (out_tensors[k])
                g_ort->ReleaseValue(out_tensors[k]);
        }
        return 0;
    }

    float *dsts[3] = {out0_data, out1_data, out2_data};
    size_t caps[3] = {out0_cap, out1_cap, out2_cap};
    size_t *writtens[3] = {out0_written, out1_written, out2_written};
    int ok = 1;
    for (int k = 0; k < 3; ++k) {
        OrtTensorTypeAndShapeInfo *oti = NULL;
        size_t elem_count = 0;
        st = g_ort->GetTensorTypeAndShape(out_tensors[k], &oti);
        if (!st && oti) {
            (void)g_ort->GetTensorShapeElementCount(oti, &elem_count);
            g_ort->ReleaseTensorTypeAndShapeInfo(oti);
        }
        if (st) {
            set_err(err_buf, err_cap, st);
            ok = 0;
            break;
        }
        float *raw_out = NULL;
        st = g_ort->GetTensorMutableData(out_tensors[k], (void **)&raw_out);
        if (st || !raw_out) {
            set_err(err_buf, err_cap, st);
            ok = 0;
            break;
        }
        size_t to_copy = elem_count < caps[k] ? elem_count : caps[k];
        memcpy(dsts[k], raw_out, to_copy * sizeof(float));
        if (writtens[k])
            *writtens[k] = to_copy;
    }

    for (int k = 0; k < 3; ++k)
        g_ort->ReleaseValue(out_tensors[k]);
    return ok;
}

/* Runs single float32 input -> four float32 output tensors in one dispatch. */
int kestrel_ort_run_f32_quad(KestrelOrtSession *s, const float *in_data, size_t in_count,
                             const int64_t *in_dims, size_t in_ndim, size_t out0_index,
                             float *out0_data, size_t out0_cap, size_t *out0_written,
                             size_t out1_index, float *out1_data, size_t out1_cap,
                             size_t *out1_written, size_t out2_index, float *out2_data,
                             size_t out2_cap, size_t *out2_written, size_t out3_index,
                             float *out3_data, size_t out3_cap, size_t *out3_written,
                             char *err_buf, size_t err_cap)
{
    if (!s || !g_ort || !in_data || !in_dims || !out0_data || !out1_data || !out2_data ||
        !out3_data || out0_index >= s->output_count || out1_index >= s->output_count ||
        out2_index >= s->output_count || out3_index >= s->output_count) {
        copy_str(err_buf, err_cap, "Invalid ORT quad run arguments");
        return 0;
    }

    OrtValue *in_tensor = NULL;
    OrtStatus *st = g_ort->CreateTensorWithDataAsOrtValue(
        s->cpu_mem, (void *)in_data, in_count * sizeof(float), in_dims, in_ndim,
        ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT, &in_tensor);
    if (st) {
        set_err(err_buf, err_cap, st);
        return 0;
    }

    const char *in_names[1] = {s->input_name};
    const char *out_names[4] = {s->output_names[out0_index], s->output_names[out1_index],
                                s->output_names[out2_index], s->output_names[out3_index]};
    OrtValue *out_tensors[4] = {NULL, NULL, NULL, NULL};
    st = g_ort->Run(s->session, NULL, in_names, (const OrtValue *const *)&in_tensor, 1, out_names,
                    4, out_tensors);
    g_ort->ReleaseValue(in_tensor);
    if (st || !out_tensors[0] || !out_tensors[1] || !out_tensors[2] || !out_tensors[3]) {
        set_err(err_buf, err_cap, st);
        for (int k = 0; k < 4; ++k) {
            if (out_tensors[k])
                g_ort->ReleaseValue(out_tensors[k]);
        }
        return 0;
    }

    float *dsts[4] = {out0_data, out1_data, out2_data, out3_data};
    size_t caps[4] = {out0_cap, out1_cap, out2_cap, out3_cap};
    size_t *writtens[4] = {out0_written, out1_written, out2_written, out3_written};
    int ok = 1;
    for (int k = 0; k < 4; ++k) {
        OrtTensorTypeAndShapeInfo *oti = NULL;
        size_t elem_count = 0;
        st = g_ort->GetTensorTypeAndShape(out_tensors[k], &oti);
        if (!st && oti) {
            (void)g_ort->GetTensorShapeElementCount(oti, &elem_count);
            g_ort->ReleaseTensorTypeAndShapeInfo(oti);
        }
        if (st) {
            set_err(err_buf, err_cap, st);
            ok = 0;
            break;
        }
        float *raw_out = NULL;
        st = g_ort->GetTensorMutableData(out_tensors[k], (void **)&raw_out);
        if (st || !raw_out) {
            set_err(err_buf, err_cap, st);
            ok = 0;
            break;
        }
        size_t to_copy = elem_count < caps[k] ? elem_count : caps[k];
        memcpy(dsts[k], raw_out, to_copy * sizeof(float));
        if (writtens[k])
            *writtens[k] = to_copy;
    }

    for (int k = 0; k < 4; ++k)
        g_ort->ReleaseValue(out_tensors[k]);
    return ok;
}

void kestrel_ort_session_destroy(KestrelOrtSession *s)
{
    if (!s || !g_ort)
        return;
    if (s->cpu_mem)
        g_ort->ReleaseMemoryInfo(s->cpu_mem);
    if (s->session)
        g_ort->ReleaseSession(s->session);
    if (s->opts)
        g_ort->ReleaseSessionOptions(s->opts);
    if (s->env)
        g_ort->ReleaseEnv(s->env);
    free(s);
}
