# ADR-009: Windows build toolchain

Use MSVC v143 from Visual Studio 2022 or Build Tools 2022, targeting x64, with CMake 3.28 or newer and Ninja. Install Qt through the Qt Online Installer. Use the matching **MSVC 2022 64-bit** kit, with Qt 6.11 as the minimum and 6.11.3 as the initial reference version.

MSVC fits the Windows-first process and debugging work. The prebuilt Qt kit avoids building Qt from source. Neither decision constrains the Linux compiler: keep Win32 code in the Windows backend and compiler flags scoped to the toolchain.

Qt is only needed for the GUI and its tests. The Windows installer packages the Qt runtime and provisions the Visual C++ Redistributable; users do not need developer tools.
