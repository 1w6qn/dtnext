"""Read actual process CPU affinity on Windows and POSIX."""
import os


def cpu_affinity():
    if os.name != "nt":
        return os.sched_getaffinity(0)
    import ctypes as c
    kernel = c.WinDLL("kernel32", use_last_error=True)
    kernel.GetCurrentProcess.restype = c.c_void_p
    kernel.GetProcessAffinityMask.argtypes = [c.c_void_p, c.POINTER(c.c_size_t), c.POINTER(c.c_size_t)]
    process, system = c.c_size_t(), c.c_size_t()
    if not kernel.GetProcessAffinityMask(kernel.GetCurrentProcess(), c.byref(process), c.byref(system)):
        raise c.WinError(c.get_last_error())
    return {i for i in range(c.sizeof(process) * 8) if process.value & (1 << i)}
