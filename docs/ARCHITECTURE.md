# Architecture

How Hematite runs an Xbox One title on Linux, and where each piece lives.

## The core idea: no CPU emulation

The Xbox One's CPU is an AMD Jaguar, ordinary x86-64. Titles are 64-bit
Windows PE executables built for a trimmed-down Windows kernel. So Hematite
doesn't translate instructions: it loads the executable into a Linux process
and runs its code directly on the host CPU. The work is everything *around*
the code:

- **Loading:** mapping the PE image, relocating it and linking its imports.
- **The environment Windows code expects:** thread state reachable through
  the GS segment, TLS and the calling convention.
- **The system DLLs titles call:** reimplemented in Rust (high-level
  emulation, HLE).

This makes Hematite closer to Wine than to RPCS3 or Xenia, but narrower: it
only needs the parts of Windows that console titles use, and it can model
Xbox-specific behavior directly.

```mermaid
flowchart LR
    A[".appx / .msix / folder / .exe"] --> B["hematite-package<br/>manifest, extraction"]
    B --> C["hematite-pe<br/>parse headers, imports, relocs"]
    C --> D["hematite-loader<br/>map, relocate, link imports"]
    E["hematite-kernel<br/>kernel32 / kernelx, CRT, ..."] -- resolver --> D
    D --> F["guest thread<br/>GS → TEB, run entry point"]
    F -- calls via IAT --> E
```

## Crates

| Crate | Depends on | Role |
|---|---|---|
| `hematite-pe` | nothing | Bounds-checked PE32+ parser. All input is untrusted. |
| `hematite-loader` | pe | Maps images, applies relocations, fills the IAT, creates guest threads. Knows nothing about specific DLLs. |
| `hematite-kernel` | pe, loader | Rust implementations of system DLL exports, plus the resolver that maps `dll!name` to them. |
| `hematite-package` | zip | App packages, manifests, artwork, library scanning. |
| `hematite-cli` | all | `hematite inspect` / `hematite run`; end-to-end tests. |
| `hematite-gui` | all + egui | Desktop app. |

The loader takes the resolver as a function argument, so it stays independent
of the kernel. The kernel depends on the loader only to start guest threads.

## Process model

- **CLI:** `hematite run` loads the title into its own process and runs it
  on a dedicated guest thread.
- **GUI:** the app never runs guest code itself. Pressing Play starts a
  child process (`hematite-gui __run-guest <title>`) and streams its stdout
  and stderr into the console. A crash, a hang or `ExitProcess` in the title
  can't take the UI down, and Stop simply kills the child.

One guest process holds exactly one title. Process-wide guest state (PEB,
TLS template, image base) lives in a `OnceLock` in `hematite-loader`.

## Loading a title

1. **Resolve the title** (`hematite-package::open`):
   - A **package file** (`.appx`, `.msix`) is a zip with `AppxManifest.xml` at
     its root. The manifest's `Executable` is extracted into
     `~/.cache/hematite/packages/<name>-<size>-<mtime>/`.
   - A **bundle** (`.appxbundle`, `.msixbundle`) resolves to its x64
     application package first.
   - Entry names are percent-decoded and sanitised: absolute paths and `..`
     are rejected.
   - Before running, `prepare_for_run` extracts the whole package so the
     title can find its DLLs and assets.
   - An **unpacked package folder** works the same way without extraction.
     A **bare `.exe`** is used directly.
2. **Parse** the PE (`hematite-pe`): headers, sections, imports
   (including delay-load), exports, base relocations and the TLS directory.
3. **Map** (`hematite-loader::load`):
   - Reserve `SizeOfImage` at the preferred base with `MAP_FIXED_NOREPLACE`.
     If that range is taken, map anywhere, which is allowed when the image has
     relocations or is marked `DYNAMIC_BASE` without `RELOCS_STRIPPED`.
   - Copy headers and section data.
   - Apply `DIR64`/`HIGHLOW` relocations if the image moved.
   - For every import, ask the resolver for a host address. If the host has
     none and the DLL is a guest DLL, load it (see below). Imports with no
     implementation get a **trap stub** (see below).
   - Capture the TLS template and callbacks.
   - Apply per-section page protections. Images whose section alignment is
     below the page size stay RWX.
4. **Run** (`hematite-loader::run`): build the PEB, start the guest main
   thread, enter the guest environment and call the entry point.

### Trap stubs for missing imports

An import Hematite doesn't implement still gets a valid address, so a title
can load and run until it actually *calls* something missing. Each stub is
22 bytes of machine code:

```text
mov rcx, <import index>
mov rax, <unimplemented_import handler>
jmp rax
```

The handler prints `guest called unimplemented import dll!Name` and exits
with code 70. The GUI turns these lines into the "missing functions" callouts
and records them in play history. This report is the project's main
to-do list.

### Guest DLLs

Titles ship their own libraries: RetroArch carries ANGLE (`libEGL`,
`libGLESv2`), and its emulator cores are DLLs too. `hematite-loader`'s
`dll.rs` maps them with the same code as the main image.

- **Which names load from disk.** `hematite_kernel::is_host_dll` claims
  every DLL the host implements or stands in for: kernel, C runtime,
  `vccorlib`, `msvcp`, and system or Microsoft names (`d3d*`, `dxgi`,
  `xaudio*`, `ws2_32`, `api-ms-*`...). Those are never loaded from a
  package, even when one bundles a copy. Every other name is looked up,
  case-insensitively, in the executable's folder.
- **Linking.** Exports by name and ordinal, including forwarders
  (`core_mul = helper.helper_mul`), resolved recursively. A DLL is
  registered right after it's mapped and before its imports are linked, so
  import cycles terminate.
- **Initialization.** Freshly mapped DLLs queue up in dependency order. On
  the guest main thread, before the program's entry point, each one gets
  its TLS block, its TLS callbacks and `DllMain(DLL_PROCESS_ATTACH)`, with
  `lpReserved` set for load-time DLLs. New threads get `DLL_THREAD_ATTACH`
  unless the DLL called `DisableThreadLibraryCalls`.
- **Run-time loading.** `LoadLibrary*`/`LoadPackagedLibrary` map and
  initialize on the calling thread; `GetModuleHandle`, `GetProcAddress`
  and `GetModuleFileName` work on guest DLL handles. `FreeLibrary` never
  unmaps.
- **TLS.** Each module with a TLS directory gets its own slot in the TEB's
  TLS array, written to its `_tls_index`; the main image is slot 0.

## Guest threads and the TEB

Windows x64 code finds its thread state through the **GS segment**:

| GS offset | Field |
|---|---|
| `0x08` / `0x10` | Stack base / limit |
| `0x30` | TEB self pointer |
| `0x40` / `0x48` | Process id / thread id |
| `0x58` | Thread-local storage array |
| `0x60` | PEB (`+0x10` = image base) |

glibc uses FS for its own TLS on x86-64 and never touches GS. So each guest
thread allocates a TEB and points GS at it with `arch_prctl(ARCH_SET_GS)`.
Rust and glibc code on the same thread keeps working through FS, which is
what lets guest code call straight into Rust functions.

Every guest thread (the main thread and any `CreateThread`):

1. gets a fresh TEB;
2. gets its own copy of the image's TLS template (slot 0 of the TLS array);
3. runs the image's TLS callbacks (`DLL_PROCESS_ATTACH` for the main thread,
   `DLL_THREAD_ATTACH` for others);
4. calls the entry point or thread start routine.

## System functions (`hematite-kernel`)

### Resolving imports

`dll_family` collapses the many names a DLL is imported under into one
implementation:

| Family | DLL names |
|---|---|
| `kernel` | `kernelx`, `kernel32`, `kernelbase`, `api-ms-win-core-*` |
| `crt` | `msvcrt`, `ucrtbase`, `vcruntime140*`, `api-ms-win-crt-*` |

Each family has a `resolve(name)` table generated by a small `table!` macro
that maps export names to `extern "win64"` functions. Because Rust supports
the Windows x64 calling convention natively, there is no translation layer:
the guest's `call [IAT slot]` lands directly in Rust.

### Handles and synchronization (`handles.rs`, `sync.rs`)

- Guest `HANDLE`s index a table of objects: events, mutexes, semaphores,
  threads and files. Standard-stream handles are fixed values that map to
  file descriptors 0, 1 and 2.
- All waitable state sits behind **one lock and one condition variable**.
  This makes `WaitForMultipleObjects` (including wait-all) simple and
  correct. It can become finer-grained if profiling ever demands it.
- `CRITICAL_SECTION`s live in guest memory, so Hematite keys its own
  recursive locks by the structure's address. SRW locks currently reuse the
  same exclusive lock.
- `TlsAlloc`/`TlsGetValue` and `FlsAlloc` are backed by Rust thread-locals.
- `GetLastError` is a Rust thread-local.

### The C runtime (`crt/`)

UWP titles link the Universal CRT; mingw-built homebrew links msvcrt. Both
use one implementation.

- **Startup:** `__getmainargs`, `_initterm`, `atexit`/onexit tables and
  `exit` run the title's constructors and destructors. `exit` runs atexit
  handlers and flushes streams before leaving.
- **Streams:** guest `FILE*` values are opaque addresses. stdin, stdout and
  stderr live in a static block laid out like msvcrt's `_iob` (48 bytes per
  entry), because titles index it directly. `fopen` hands out small heap
  blocks. A registry maps each address to a buffered host stream.
- **Formatting:** `crt/format.rs` implements printf with **Microsoft**
  semantics (32-bit `long`, `%I64d`, `%S` for wide strings, uppercase
  16-digit `%p`, at-least-two-digit exponents, `_vsnprintf` truncation rules)
  and has unit tests.
- **Variadic functions:** stable Rust can't define C-variadic functions. The
  Windows x64 convention helps: callers always reserve 32 bytes of home space
  for the four register arguments, immediately before the stack arguments. A tiny
  assembly thunk per function spills `RCX`/`RDX`/`R8`/`R9` into that space,
  which turns the whole argument list into one contiguous array, and calls a
  normal Rust function with a pointer to it (`crt/variadic.rs`). `va_list` is
  the same kind of pointer, so `vprintf` and friends share the formatter.
- Strings, memory and math mostly forward to the host libc, with Windows
  type widths (`strtol` returns a 32-bit `long`, for example).

### Exceptions (`seh.rs`)

Windows x64 exceptions are table-based. Every non-leaf function has a
`RUNTIME_FUNCTION` in the image's `.pdata` pointing at `UNWIND_INFO` that
describes its prologue, and language handlers are found through the same
tables:

- `__C_specific_handler` for C `__try`;
- `__gxx_personality_seh0` for GCC C++;
- `__CxxFrameHandler3` for MSVC-ABI C++ (`cxx.rs`, see below).

Hematite implements the OS side:

- **Lookup:** `RtlLookupFunctionEntry` binary-searches the `.pdata` of the
  image containing an address. The loader keeps a registry of mapped images
  for this.
- **Unwinding:** `RtlVirtualUnwind` interprets every unwind code (pushes,
  allocations, frame register, saved GPRs and XMMs, machine frames) and
  chained unwind info. It undoes only the prologue instructions that have
  already run.
- **Dispatch:** `RaiseException` captures its caller's full `CONTEXT` in a
  small assembly thunk, runs vectored handlers, then walks frames calling
  exception handlers (search phase).
- **Unwind phase:** a handler that accepts the exception calls
  `RtlUnwindEx`, which walks again calling unwind handlers (destructors,
  `__finally`) up to the target frame, then resumes there through
  `RtlRestoreContext`.
- **Hopping over the host dispatcher:** on Windows the dispatcher lives in
  ntdll and has unwind tables itself, so walks pass through it naturally. Our
  dispatcher is Rust. When a walk reaches host code, it instead continues
  from the innermost **resume point**: the raise point of the active
  dispatch, or the frame an active unwind is currently processing. That makes
  "collided" unwinds work, which GCC relies on for every cleanup in a middle
  frame: its unwind handler raises a fresh exception to run the cleanup.
  Resume points belonging to abandoned host frames are dropped whenever
  execution jumps back into guest code.
- **Hops only go outward.** A walk that reaches host code continues from
  the innermost resume point *above* it on the stack. Resume points deeper
  than the current position belong to frames the walk has already passed,
  and none above means the walk reached the thread's entry.
- **Consolidated unwinds:** an unwind whose record is
  `STATUS_UNWIND_CONSOLIDATE` calls the callback in its first parameter once
  it reaches the target frame, then resumes at the address the callback
  returns. While the callback runs, walks from inside it continue at the
  target frame, like Windows' consolidation frame.
- **No handler:** the `SetUnhandledExceptionFilter` filter runs, then the
  process exits with the exception code (Windows semantics).
- **Debugging:** `HEMATITE_TRACE_SEH=1` traces every frame visited, and a
  guest `abort()` prints a backtrace with image-relative addresses (for
  `addr2line`).

### The C++/CX runtime (`cx.rs`)

UWP titles written in C++/CX (`/ZW`) call `vccorlib140_app.dll` for their
object model:

- **`ref new`** calls `Heap::Allocate(offset, size)`, which returns the
  object together with a 32-byte **control block** (strong and weak counts,
  a pointer back to the object). The block is also the object's
  `IWeakReference`. The object stores a pointer to its block at `offset`.
  Objects up to 128 bytes share one allocation with their block, and
  `ControlBlock::ReleaseTarget` frees larger ones once the strong count is
  gone.
- **`Platform::Exception^`** is a 120-byte COM object (IInspectable,
  IStringable/IPrintable, IClosable) with its HRESULT at offset 64.
  `__abi_WinRTraise*Exception` throws one **by pointer** through the normal
  C++ machinery, so `catch (Platform::Exception^)` works. The `ThrowInfo`
  tables for these throws are built at start-up in a small executable block
  that acts as their "image base". A catch parameter of a handle type gets
  its own reference.
- **Activation** (`GetActivationFactoryByPCWSTR`, `RoGetActivationFactory`)
  provides no classes yet. It reports each class a title asks for, which is
  how the next WinRT work gets chosen.

Wine's vccorlib140 (LGPL-2.1+) served as the behavioral reference for these
layouts; no code is copied from it.

### MSVC C++ exceptions (`cxx.rs`)

Code built for the Microsoft C++ ABI (MSVC, or Clang targeting
`x86_64-pc-windows-msvc`) throws through `_CxxThrowException` and catches
through `__CxxFrameHandler3`:

- **Throw** raises SEH exception `0xE06D7363` carrying the object, its
  `ThrowInfo` (destructor, and the list of types it can be caught as) and
  the thrower's image base. `throw;` re-raises the exception being handled.
- **Tables.** Each function's `FuncInfo` has an IP-to-state map, an unwind
  map (each state's parent and cleanup funclet) and try blocks with their
  handlers. Catch blocks and cleanups are separate funclets with their own
  `.pdata` entries; they receive the parent function's frame in RDX.
- **Search:** find the state at the frame's PC, then the first handler of
  an enclosing try block whose type matches one of the thrown object's
  catchable types (by type descriptor name, with reference, const and
  by-reference-only rules).
- **Catch:** a consolidated unwind to the catching frame runs destructors in
  the frames in between and in the try block. Its callback builds the catch
  parameter (by reference, bitwise, or with the copy constructor, adjusting
  for base classes), runs the catch funclet on top of the current stack,
  where the thrown object (in the thrower's frame) is still intact,
  destroys the object and resumes at the address the funclet returns.
- **While a catch block runs,** the parent frame's "unwind help" slot holds
  the state enclosing the try, so an exception escaping the catch isn't
  matched against the same try again. An exception leaving a catch funclet
  destroys the object it was handling, unless it's that same object
  rethrown or an enclosing catch still uses it.

`__CxxFrameHandler4` (FH4, MSVC 2019's default) carries the same
information in compressed form and shares the code above:

- Integers are variable-length (the low bits of the first byte give the
  length), and most addresses are RVAs or offsets from the function start.
- Unwind entries are chained by backward byte offsets, which are decoded
  into parent state indices.
- Every catch funclet has its own descriptor, flagged "is catch", with the
  offset where the parent frame pointer is saved. A catch entry can list
  one or two continuation addresses, and with two the funclet's return
  value picks one.
- FH4 frames have no unwind-help slot. While a catch block runs, the
  catching frame's states come from the running-catch list instead: the
  try's catch level for the search phase, its first state for unwinding.

Wine's handler4.c was the format reference, checked against the 680 FH4
functions in RetroArch's executable. No open-source compiler emits FH4, so
unit tests cover the decoder and RetroArch covers the rest.

`ExitThread` (and `_endthreadex`) leave guest code from any depth through a
small trampoline (`hematite_guest_call`) that saved the host registers when
the thread entered guest code.

### The C++ library runtime (`stl.rs`, `stlexc.rs`, `ppl.rs`, `iostream.rs`)

`msvcp140` exports what the STL headers' inline code calls. Much of it is
members of C++ classes the title's own code also touches, so objects are
laid out exactly as Microsoft's open-source STL declares them, and virtual
calls go through each object's own vtable (a title's `basic_stringbuf`
overrides `basic_streambuf`'s virtuals, and our `sputn` reaches them).

- **Exceptions.** `std::_Xlength_error` and the other throwers are small
  stubs that jump to a capturing thunk, so the throw starts at the guest's
  call site. The object is a `std::exception` layout with our vtable
  (`~exception`, `what`), thrown with `ThrowInfo` tables that list every
  base class by name.
- **`exception_ptr`.** Holds a copy of the thrown object, made with the
  copy constructor its `CatchableType` names; `rethrow_exception` throws a
  fresh copy.
- **Concurrency (PPL).** Each chore runs on a thread of its own. With no
  COM apartments, there is no context to capture, and continuations run
  where the task completes.
- **Streams and locales.** One locale (the classic "C"), whose `ctype<char>`
  facet sits at a fixed index; `basic_istream`/`basic_ostream` find their
  `basic_ios` through the virtual base table, as MSVC lays out virtual
  inheritance. Numbers are formatted and parsed as the "C" `num_put` and
  `num_get` do.

### WinRT classes (`com.rs`, `storage.rs`, `sysinfo.rs`)

Classes a title activates are host objects built with a small COM helper:

- **Objects:** each interface slot is two words, the vtable and a pointer
  back to the object, so a method finds its object from whichever
  interface it was called on. `IUnknown`/`IInspectable` are shared, and ref
  counting is atomic.
- **Traps:** interfaces declare every method in vtable order. Methods not
  written yet get a generated trap that reports
  `Class!Interface.Method` and exits with code 70, like a missing import.
  `QueryInterface` for an interface we don't have is reported once.
- **Registry:** `com::activation_factory` maps class names to factories.
  Activation through vccorlib or `RoGetActivationFactory` goes there, and
  an unknown class is reported by name.

Classes so far:

- **`Windows.Storage.ApplicationData`:** the title's local, roaming,
  temporary and cache folders, as `StorageFolder` objects (`Name`, `Path`).
- **`Windows.ApplicationModel.Package`:** `Package.Current.InstalledLocation`,
  the package root.
- **`Windows.System.Profile.AnalyticsInfo`:** reports device family
  `Windows.Xbox` (an Xbox One X) so titles take their Xbox code paths.

### The UWP app model (`appmodel.rs`, `window.rs`)

`CoreApplication::Run(source)` drives a title's view through Windows'
lifecycle: `CreateView`, `Initialize(CoreApplicationView)`,
`SetWindow(CoreWindow)`, `Load`, the view's `Activated` event (with launch
arguments), then the title's own `Run` loop, then `Uninitialize`. A failing
step ends `Run` with its HRESULT, as on Windows.

- **The window** is a winit window on the UI thread. Nothing runs it in the
  background: the title's loop calls `CoreDispatcher::ProcessEvents`, which
  pumps the host event loop and turns close, resize, visibility and focus
  changes into `Closed`, `SizeChanged`, `VisibilityChanged` and `Activated`.
  Without a display everything still works, minus the window.
- **`RunAsync`** queues a callback that the next `ProcessEvents` runs; its
  `IAsyncAction` (`asyncop.rs`) completes with the callback's result.
- **Events** keep their delegates (with a reference) per event source;
  tokens are process-wide.
- **Around the window:** `DisplayInformation` (96 DPI, 100 %, landscape),
  `HdmiDisplayInformation` (1080p60, which Xbox titles query for their
  resolution), `ApplicationView` (bounds mode, full screen and similar
  settings, remembered but not applied to the host window yet),
  `SystemNavigationManager` (back button) and `PackageCatalog`.
- **`GlobalizationPreferences`** reports the host locale as the user's
  language, through a string `IVectorView` (`collections.rs`). Generic
  interface IDs are computed from the type signature, as WinRT does.
- Interface layouts come from the Windows metadata, via the `windows`
  crate's generated bindings.

`HEMATITE_TRACE_WINRT=1` logs every activation, `QueryInterface`,
`RunAsync` and async completion.

### Input (`keys.rs`, `gamepad.rs`, `input.rs`)

- **Keyboard:** window key events become Windows virtual-key codes and
  set-1 scan codes (`keys.rs`). Each press is delivered the Windows way:
  the dispatcher's `AcceleratorKeyActivated` first, then the window's
  `KeyDown`/`KeyUp` unless it was handled, plus `CharacterReceived` for
  typed text. `CoreWindow::GetKeyState`/`GetAsyncKeyState` read the same
  key table.
- **Gamepads** come straight from Linux evdev (`gamepad.rs`):
  `/dev/input/event*` devices with gamepad buttons, rescanned every two
  seconds and read without blocking when a title polls XInput. The mapping
  follows the xpad driver's Xbox layout; sticks and triggers are scaled
  from each device's ranges (Y axes flipped), and the d-pad comes from hat
  axes or d-pad buttons. Up to four controllers are XInput users 0-3.
  Rumble and battery levels aren't real yet.
- **Mouse and touch:** cursor moves, buttons, the wheel (120 per notch),
  enter/leave and touch contacts become `PointerMoved`/`Pressed`/
  `Released`/`WheelChanged`/`Entered`/`Exited`, with `PointerPoint`
  objects (position in DIPs, id, frame, timestamp, contact) and their
  properties (buttons, wheel, update kind), on a mouse or touch
  `PointerDevice`. `CoreWindow.PointerCursor` is real: setting it to null
  hides the cursor, as games do; cursor shapes aren't applied yet.
- **Scripted input:** `HEMATITE_INPUT="2500:Down,3000:click=600;330"` plays
  key presses, `move=x;y`, `click=x;y` and `wheel=n` (milliseconds after
  the window opened, DIPs). With `HEMATITE_SCREENSHOT` it gives repeatable
  checks without a person at the keyboard.

### Audio (`audio.rs`)

XAudio2 is mixed by the host. The engine (`IXAudio2`) is COM; voices and
callbacks are plain vtables, and XAudio2's structures are byte-packed.

- **Mixing** runs on a guest thread, because it calls into the title. Every
  10 ms it mixes all started source voices into the mastering voice's
  format (float stereo, 48 kHz by default), with 8/16/32-bit PCM and float
  input, linear resampling (source rate times frequency ratio), mono or
  stereo mapping and volume. It reports buffer start, buffer end, loop end
  and stream end, plus pass start and end, through the voice callbacks,
  and calls engine callbacks around each pass. Submix voices and send
  routing aren't modeled: everything reaches the master.
- **Output** goes through `libpulse-simple` (loaded at run time; PipeWire
  provides it). Its blocking writes pace the mixer. Without an audio server,
  or with `HEMATITE_AUDIO=off` (the tests use it), the mixer runs on a
  10 ms timer, so titles behave the same, silently.

### Networking (`net.rs`)

Winsock maps one to one onto Linux sockets; a `SOCKET` is the file
descriptor. What gets translated:

- **Constants:** `AF_INET6` (23 vs 10), `SOL_SOCKET` (`0xFFFF` vs 1),
  socket options (reuse, keep-alive, broadcast, buffers, timeouts, linger,
  `SO_ERROR`, `TCP_NODELAY`, `IPV6_V6ONLY`...), `MSG_WAITALL`, poll bits,
  and the `AI_*`/`NI_*` resolver flags.
- **Structures:** the family in `sockaddr`, Windows' field order in
  `ADDRINFOA` (results are rebuilt and freed by our `freeaddrinfo`),
  `WSADATA`'s x64 layout, `fd_set` (count plus array; `select` runs on
  `poll`), millisecond option timeouts, the 16-bit `linger`.
- **Errors:** errno to `WSA*` codes, per thread, visible through
  `WSAGetLastError` and `GetLastError`. A non-blocking `connect` says
  `WSAEWOULDBLOCK`, and `EAI_*` becomes `WSAHOST_NOT_FOUND` and friends.
- Sends use `MSG_NOSIGNAL`, so a closed peer never raises `SIGPIPE`.
- Exports exist by name and by Winsock's classic ordinals.

### Graphics (`gles.rs`, `graphics.rs`)

**GL ES passthrough.** Titles that ship ANGLE (`libEGL.dll`,
`libGLESv2.dll`: GL ES implemented on Direct3D 11) get the host's EGL and
GL ES instead; those two names belong to the host like system DLLs.

- **GL ES:** `tools/gen_gles.py` turns Khronos' `gl.xml` into
  `gles_gen.rs`: a wrapper for every GL ES 2.0-3.2 command (plus the
  extensions titles name) with the Windows calling convention, calling the
  host function (looked up on first use) with the System V one. Rust does
  the argument conversion; the generator only needs exact types. Debug
  callbacks are ignored, since a guest function can't be called with the
  host's convention.
- **EGL** is translated by hand. There's one display, on the host window's
  Wayland or X11 connection, whatever platform the title asks for (ANGLE's
  D3D11). `eglCreateWindowSurface` receives the title's `CoreWindow`; it
  creates a `wl_egl_window` (Wayland) or uses the X11 window, and Wayland
  EGL windows are resized to follow the host window before each swap.
  ANGLE-only attributes are dropped. `eglQueryString(EGL_EXTENSIONS)` adds
  ANGLE's platform extensions, which titles check for.
- `LoadLibrary("libGLESv2.dll")` + `GetProcAddress` works too: every name
  the host answers for gets a module handle.

**Before Direct3D.** DXGI hands out a real factory that lists no adapters,
and swap chains report `DXGI_ERROR_UNSUPPORTED`: what Windows says without
a usable GPU. Titles handle that and carry on.

**Direct3D 11 on Vulkan (`d3d11/`, `vk.rs`).** On a Vulkan 1.3 GPU with
`VK_KHR_push_descriptor` (`HEMATITE_D3D11=0` turns it off).

- *Device and resources (`d3d11/mod.rs`):* buffers, 2D textures (mips,
  arrays, cubes, block-compressed formats), render-target, depth-stencil
  and shader-resource views, blend/depth/rasterizer/sampler states, input
  layouts, vertex and pixel shaders.
- *Shaders (`dxbc.rs`, `spirv.rs`):* Shader Model 4/5 bytecode is
  translated to SPIR-V when it's created. Every register is four 32-bit
  lanes kept as floats and bitcast for integer instructions; control flow
  maps onto SPIR-V's structured constructs. Resources get fixed bindings in
  one push-descriptor set. Vertex, pixel and geometry shaders are
  translated; tessellation and compute shaders aren't yet.
- *Context (`context.rs`):* draws are recorded into one Vulkan command
  buffer inside a dynamic-rendering pass for the bound targets; pipelines
  are built on first use per shader/layout/target/blend combination, with
  everything else dynamic state. D3D's upward clip-space Y becomes a
  negative-height viewport. Every image stays in `GENERAL` layout with full
  barriers between non-draw operations; `Map` for reading and `Present`
  submit and wait. `Map(WRITE_DISCARD)` renames the buffer, reusing old
  versions once the GPU is done with them.
- *DXGI (`dxgi.rs`):* one adapter (the GPU) with one output, `IDXGIDevice`,
  and swap chains for `CoreWindow`, a window Hematite opens (HWND), or
  composition (off screen). `Present` blits the back buffer into a Vulkan
  swapchain on the window (Wayland or Xlib surface).
- *HLSL (`compiler.rs`):* `D3DCompile` forwards to vkd3d's
  `libvkd3d-utils-1.dll`. Release archives ship it (with the MinGW runtime
  it needs) in a `dlls` folder next to Hematite's binaries; guest DLLs are
  searched for there, then in mingw-w64's runtime folder when installed.

`HEMATITE_SCREENSHOT=frame.ppm` saves the frame a GL title presents three
seconds (or `HEMATITE_SCREENSHOT_MS`) after its first one, read back from
its own surface, and prints the frame rate so far.

### Paths

Guest paths are converted by `host_path`: backslashes become slashes, `C:`
(or no drive) is the host's root, and `E:` is the **USB drive**: a host
folder (`HEMATITE_USB_DRIVE`, default `~/.local/share/hematite/usb`) that
titles see as removable storage, like a USB stick on an Xbox
(`GetLogicalDrives` reports C and E, `GetDriveType` says E is removable). Hematite hands out host paths in that form
(`C:\home\...`). Each title's app data lives in
`$XDG_DATA_HOME/hematite/appdata/<package identity>/` (`LocalState`,
`RoamingState`, `TempState`, `LocalCache`). A real virtual file system,
with fixed `C:` locations and a read-only package root, is still on the
roadmap.

## The desktop app (`hematite-gui`)

- **Pages:** Library, Title, Console and Settings in a sidebar layout.
  `app.rs` holds the state and pages; `widgets.rs` has the custom-drawn
  controls and vector icons; `theme.rs` has the palettes, accent derivation
  and fonts (Inter, bundled under the OFL).
- **Compatibility** on cards is the share of a title's imports that the
  kernel can resolve, computed by parsing the executable (`inspect.rs`).
- **Settings** live in `~/.config/hematite/settings.toml`, **play history**
  in `history.toml` and **per-title settings** in `titles.toml` next to it.
  All are written atomically (temp file, then rename).
- **Title settings** (the title page's card) become environment variables
  for the guest process: *Run as Windows PC* sets
  `HEMATITE_DEVICE_FAMILY=Windows.Desktop`, *Mute* sets `HEMATITE_AUDIO=off`,
  and extra `NAME=value` lines pass through. The CLI's `run --desktop
  --mute` sets the same variables.
- **Artwork** comes from the manifest (`Square150x150Logo`, falling back to
  `Logo`), resolving MRT qualifier variants like `Logo.scale-200.png`.
- **Automation:** `HEMATITE_GUI_SCREENSHOT` and related variables render a
  page, optionally run a title, save a screenshot and quit. It's used to check
  UI changes without a person at the keyboard.

## Portability

Only x86-64 Linux is supported today. The x86-specific parts are confined to
`hematite-loader` (GS/TEB setup, trap stubs) and `hematite-kernel` (the
`extern "win64"` exports and the variadic thunks). The PE parser, package
handling and most of the GUI are portable. ARM64 support is planned on top of
FEX-Emu or Box64, without our own recompiler; see
[ROADMAP.md](ROADMAP.md#arm64-hosts-planned-via-fex-emu-or-box64).

## Security

Hematite is **not a sandbox**. A title runs as native code inside a normal
Linux process, with your user's permissions. Only run software you trust,
just as you would with any native program or with Wine. Package extraction
rejects path traversal, and the PE parser bounds-checks everything. But once a
title runs, it can do anything your user account can.

## Known gaps

- No hardware exceptions: an access violation is a Linux `SIGSEGV`, not an SEH
  exception, so titles can't catch their own crashes yet.
- SEH epilogue detection is missing, which only matters for asynchronous
  exceptions. `longjmp` doesn't run unwind handlers.
- Direct3D 11 has no tessellation or compute shaders, unordered access
  views, queries or deferred contexts yet, and there's no Direct3D 12. No
  rumble, battery levels or cursor shapes. XAudio2 has no effects, filters or submix routing, and
  WASAPI isn't implemented.
- Guest DLLs are never unloaded, and there's no `DLL_PROCESS_DETACH` or
  `DLL_THREAD_DETACH` yet.
- Code-page conversion handles UTF-8 and Latin-1 only.
- The guest environment block is empty.
