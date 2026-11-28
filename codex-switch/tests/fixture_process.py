"""Stop only exact, verified isolated fixture processes; no process-name matching."""
import ctypes
from pathlib import Path


def stop_fixture(pid, base, allowed=()):
    # taskkill /T requires process enumeration, unavailable in some
    # sandboxes. Use an exact handle and verify the fixture path first.
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.OpenProcess.restype = ctypes.c_void_p
    kernel.QueryFullProcessImageNameW.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_wchar_p, ctypes.POINTER(ctypes.c_ulong)]
    kernel.TerminateProcess.argtypes = [ctypes.c_void_p, ctypes.c_uint]
    kernel.WaitForSingleObject.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
    kernel.CloseHandle.argtypes = [ctypes.c_void_p]
    handle = kernel.OpenProcess(0x1000 | 1 | 0x100000, False, pid)
    if not handle:
        return
    try:
        if kernel.WaitForSingleObject(handle, 0) == 0:
            return
        path = ctypes.create_unicode_buffer(32768)
        size = ctypes.c_ulong(len(path))
        assert kernel.QueryFullProcessImageNameW(handle, 0, path, ctypes.byref(size))
        actual = Path(path.value).resolve()
        assert actual.is_relative_to(base.resolve()) or actual in {p.resolve() for p in allowed}, actual
        kernel.TerminateProcess(handle, 1)
        assert kernel.WaitForSingleObject(handle, 5000) == 0
    finally:
        kernel.CloseHandle(handle)
