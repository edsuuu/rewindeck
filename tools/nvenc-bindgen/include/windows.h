// O pouco do Windows que o cabeçalho do NVENC cita. O Rust usa os tipos da crate `windows` no lugar destes.
#pragma once
typedef struct _GUID { unsigned int Data1; unsigned short Data2, Data3; unsigned char Data4[8]; } GUID;
typedef struct tagRECT { int left, top, right, bottom; } RECT;
