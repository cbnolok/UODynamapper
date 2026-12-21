// Compiles in.hlsl with FXC (fxcnative.dll, a native d3dcompiler_47.dll) as wgpu's DX12 backend does; args.txt holds
// "<entry> <target>" (e.g. "main cs_5_1"). Prints the messages; exit 0 when compiled, 1 when refused. Built and run by
// fxc_check.sh: no C runtime, only kernel32, so clang and lld-link make it on Linux with Wine's import library.
typedef unsigned long long SIZE_T;
typedef void *HANDLE;
typedef long HRESULT;
typedef int BOOL;
typedef unsigned int UINT;
typedef unsigned long DWORD;
__declspec(dllimport) HANDLE __stdcall LoadLibraryA(const char *);
__declspec(dllimport) void *__stdcall GetProcAddress(HANDLE, const char *);
__declspec(dllimport) HANDLE __stdcall CreateFileA(const char *, DWORD, DWORD, void *, DWORD, DWORD, HANDLE);
__declspec(dllimport) BOOL __stdcall ReadFile(HANDLE, void *, DWORD, DWORD *, void *);
__declspec(dllimport) BOOL __stdcall WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
__declspec(dllimport) DWORD __stdcall GetFileSize(HANDLE, DWORD *);
__declspec(dllimport) HANDLE __stdcall GetStdHandle(DWORD);
__declspec(dllimport) void *__stdcall VirtualAlloc(void *, SIZE_T, DWORD, DWORD);
__declspec(dllimport) __declspec(noreturn) void __stdcall ExitProcess(UINT);

typedef struct Blob Blob;
typedef struct {
    void *query, *add_ref, *release;
    void *(__stdcall *pointer)(Blob *);
    SIZE_T (__stdcall *size)(Blob *);
} BlobVtbl;
struct Blob { BlobVtbl *vtbl; };
typedef HRESULT (__stdcall *D3DCompileFn)(const void *, SIZE_T, const char *, const void *, void *, const char *,
    const char *, UINT, UINT, Blob **, Blob **);

static void out(const char *text, DWORD length) {
    DWORD written;
    WriteFile(GetStdHandle((DWORD)-11), text, length, &written, 0);
}

static char *read_all(const char *path, DWORD *length) {
    HANDLE file = CreateFileA(path, 0x80000000u, 1, 0, 3, 0x80, 0);
    if (file == (HANDLE)-1) { out("cannot open input\n", 18); ExitProcess(2); }
    *length = GetFileSize(file, 0);
    char *data = VirtualAlloc(0, *length + 1, 0x3000, 4);
    DWORD got;
    ReadFile(file, data, *length, &got, 0);
    data[*length] = 0;
    return data;
}

__declspec(noreturn) void mainCRTStartup(void) {
    HANDLE dll = LoadLibraryA("fxcnative.dll");
    if (!dll) { out("cannot load fxcnative.dll\n", 26); ExitProcess(3); }
    D3DCompileFn compile = (D3DCompileFn)GetProcAddress(dll, "D3DCompile");
    DWORD source_length, args_length;
    char *source = read_all("in.hlsl", &source_length);
    char *args = read_all("args.txt", &args_length);
    char *target = args;
    while (*target && *target != ' ') target++;
    *target++ = 0;
    for (char *end = target; *end; end++) if (*end == '\n' || *end == '\r' || *end == ' ') *end = 0;
    Blob *code = 0, *errors = 0;
    // D3DCOMPILE_ENABLE_STRICTNESS, as wgpu-hal's compile_fxc.
    HRESULT result = compile(source, source_length, "shader", 0, 0, args, target, 1u << 11, 0, &code, &errors);
    if (errors) {
        // The message blob ends with the terminating zero.
        const char *text = errors->vtbl->pointer(errors);
        SIZE_T length = errors->vtbl->size(errors);
        while (length > 0 && text[length - 1] == 0) length--;
        out(text, (DWORD)length);
    }
    ExitProcess(result < 0 ? 1 : 0);
}
