# Read-only observer for the two owned Synvelis PD-01/02 fixture windows.
# No desktop enumeration, input, window mutation, or foreign HWND capture.
param(
    [Parameter(Mandatory=$true)][UInt64]$HostWindow,
    [Parameter(Mandatory=$true)][UInt64]$Container,
    [Parameter(Mandatory=$true)][UInt32]$OwnerPid,
    [Parameter(Mandatory=$true)][ValidateSet("RuviformTestEditor","RuviformClapTestEditor")][string]$FixtureClass,
    [UInt64]$RetiredChild = 0
)
$ErrorActionPreference = "Stop"
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class OwnedEditorObservation {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct GuiThreadInfo {
        public uint cbSize, flags;
        public IntPtr hwndActive, hwndFocus, hwndCapture, hwndMenuOwner, hwndMoveSize, hwndCaret;
        public Rect rcCaret;
    }
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetParent(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint cmd);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder value, int capacity);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect rect);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern bool GetGUIThreadInfo(uint tid, ref GuiThreadInfo info);
    [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr h);
    [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr h, IntPtr dc);
    [DllImport("gdi32.dll")] public static extern uint GetPixel(IntPtr dc, int x, int y);
}
'@
function NativePtr([UInt64]$value) { return [IntPtr]([Int64]$value) }
function WindowClass([IntPtr]$handle) {
    $name = [System.Text.StringBuilder]::new(256)
    $count = [OwnedEditorObservation]::GetClassName($handle, $name, 256)
    if ($count -eq 0) { throw "owned fixture window class unavailable" }
    return $name.ToString()
}
$hostHwnd = NativePtr $HostWindow
$containerHwnd = NativePtr $Container
[UInt32]$hostPid = 0
$hostThread = [OwnedEditorObservation]::GetWindowThreadProcessId($hostHwnd, [ref]$hostPid)
if ($hostThread -eq 0 -or $hostPid -ne $OwnerPid) { throw "host identity mismatch" }
if ($RetiredChild -ne 0) {
    # The saved handles came from the previous verified observation.
    @{ child_gone = (-not [OwnedEditorObservation]::IsWindow((NativePtr $RetiredChild)));
       container_gone = (-not [OwnedEditorObservation]::IsWindow($containerHwnd)) } | ConvertTo-Json -Compress
    exit 0
}
[UInt32]$containerPid = 0
$containerThread = [OwnedEditorObservation]::GetWindowThreadProcessId($containerHwnd, [ref]$containerPid)
if ($containerThread -eq 0 -or $containerPid -ne $OwnerPid -or
    [OwnedEditorObservation]::GetParent($containerHwnd) -ne $hostHwnd -or
    (WindowClass $containerHwnd) -ne "RuviformSlotContainer") { throw "canonical container ownership mismatch" }

# Only direct children of the exact canonical container, bounded.
$child = [OwnedEditorObservation]::GetWindow($containerHwnd, 5)  # GW_CHILD
$children = @()
for ($i = 0; $child -ne [IntPtr]::Zero -and $i -lt 16; $i++) {
    if ([OwnedEditorObservation]::GetParent($child) -ne $containerHwnd) { throw "non-child window" }
    if ((WindowClass $child) -eq $FixtureClass) { $children += $child }
    $child = [OwnedEditorObservation]::GetWindow($child, 2) # GW_HWNDNEXT
}
if ($child -ne [IntPtr]::Zero -or $children.Count -ne 1) { throw "expected exactly one actual fixture child" }
$child = $children[0]
[UInt32]$childPid = 0
$tid = [OwnedEditorObservation]::GetWindowThreadProcessId($child, [ref]$childPid)
if ($tid -eq 0 -or $childPid -eq $OwnerPid) { throw "fixture is not in actual child process" }
$rect = New-Object OwnedEditorObservation+Rect
$parentRect = New-Object OwnedEditorObservation+Rect
if (-not [OwnedEditorObservation]::GetWindowRect($child,[ref]$rect) -or
    -not [OwnedEditorObservation]::GetWindowRect($containerHwnd,[ref]$parentRect)) { throw "real bounds unavailable" }
$width = $rect.Right - $rect.Left
$height = $rect.Bottom - $rect.Top
if ($width -le 0 -or $height -le 0) { throw "empty child bounds" }
$focus = New-Object OwnedEditorObservation+GuiThreadInfo
$focus.cbSize = [UInt32][Runtime.InteropServices.Marshal]::SizeOf($focus)
if (-not [OwnedEditorObservation]::GetGUIThreadInfo($tid, [ref]$focus)) { throw "focus observation unavailable" }
# Read one actual pixel from the verified owned child DC (not a generated image).
$dc = [OwnedEditorObservation]::GetDC($child)
if ($dc -eq [IntPtr]::Zero) { throw "owned child DC unavailable" }
try {
    $pixel = [OwnedEditorObservation]::GetPixel($dc, [int]($width / 2), [int]($height / 2))
} finally {
    [void][OwnedEditorObservation]::ReleaseDC($child, $dc)
}
@{
    child = [UInt64]$child.ToInt64(); child_pid = $childPid
    x = $rect.Left; y = $rect.Top; width = $width; height = $height
    container_x = $parentRect.Left; container_y = $parentRect.Top
    visible = [OwnedEditorObservation]::IsWindowVisible($child)
    focused = ($focus.hwndFocus -eq $child)
    pixel = $pixel
} | ConvertTo-Json -Compress
