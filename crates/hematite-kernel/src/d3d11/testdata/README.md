Compiled test shaders for the DXBC → SPIR-V translator.

The `.dxbc` files were compiled from the `.hlsl` sources next to them with
vkd3d's `vkd3d-compiler.exe` (Fedora's `mingw64-vkd3d`), run under Hematite
itself:

    hematite run vkd3d-compiler.exe -- -x hlsl -p vs_4_0 -e vs -b dxbc-tpf -o rich_vs.dxbc rich.hlsl
    hematite run vkd3d-compiler.exe -- -x hlsl -p ps_4_0 -e ps -b dxbc-tpf -o rich_ps.dxbc rich.hlsl
    hematite run vkd3d-compiler.exe -- -x hlsl -p ps_4_0 -e ps -b dxbc-tpf -o many_ps.dxbc many.hlsl
    hematite run vkd3d-compiler.exe -- -x hlsl -p vs_4_0 -e vs -b dxbc-tpf -o inst_vs.dxbc inst.hlsl
    hematite run vkd3d-compiler.exe -- -x hlsl -p ps_4_0 -e ps -b dxbc-tpf -o inst_ps.dxbc inst.hlsl
