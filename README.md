# StackPad

StackPad is a desktop launcher for starting, monitoring, and stopping local development projects. Windows 10/11 x64 is the first target.

The detection CLI inspects project folders without launching anything. The desktop app is not available yet.

After [building with CMake](AGENTS.md#8-commands), try it from the repository root:

```powershell
.\build\stackpad-cli.exe detect .\tests\fixtures\monorepo-front-back
```

See the [project brief](PROJECT_BRIEF.md) and [implementation plan](PLAN.md).
