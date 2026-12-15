# Quick hwax-daemon client: prints status, the sensor list, then N ticks.
# Usage: powershell -ExecutionPolicy Bypass -File scripts\ws-test.ps1 [-Filter "cpu.0.load.total,gpu.0.*"] [-Ticks 5] [-IntervalMs 1000]
param(
    [string]$Url = "ws://127.0.0.1:17321/ws",
    [string]$Filter = "*",
    [int]$Ticks = 5,
    [int]$IntervalMs = 1000
)
$ErrorActionPreference = "Stop"
$ws = New-Object System.Net.WebSockets.ClientWebSocket
$ct = [Threading.CancellationToken]::None
$ws.ConnectAsync([Uri]$Url, $ct).Wait()

function Receive-Json {
    $buf = New-Object byte[] 65536
    $ms = New-Object IO.MemoryStream
    do {
        $r = $ws.ReceiveAsync([ArraySegment[byte]]::new($buf), $ct).GetAwaiter().GetResult()
        $ms.Write($buf, 0, $r.Count)
    } while (-not $r.EndOfMessage)
    [Text.Encoding]::UTF8.GetString($ms.ToArray()) | ConvertFrom-Json
}
function Send-Json($obj) {
    $bytes = [Text.Encoding]::UTF8.GetBytes(($obj | ConvertTo-Json -Compress -Depth 5))
    $ws.SendAsync([ArraySegment[byte]]::new($bytes), 'Text', $true, $ct).Wait()
}

$status = Receive-Json
"status: version=$($status.version) mode=$($status.kernel_status.mode) reason=$($status.kernel_status.reason)"

Send-Json @{ op = "sensors.list" }
$list = Receive-Json
$sensors = $list.sensors
$sensors | Format-Table id, device, name, unit -AutoSize | Out-String -Width 200

$patterns = $Filter -split ","
$ids = @($sensors | Where-Object { $id = $_.id; $patterns | Where-Object { $id -like $_.Trim() } } | ForEach-Object { $_.id })
$units = @{}; $sensors | ForEach-Object { $units[$_.id] = $_.unit }
Send-Json @{ op = "subscribe"; interval_ms = $IntervalMs; sensors = $ids }

for ($i = 0; $i -lt $Ticks; $i++) {
    $msg = Receive-Json
    if ($msg.op -ne "tick") { $msg | ConvertTo-Json -Compress; continue }
    "--- tick $($i + 1) ts_ms=$($msg.ts_ms)"
    $msg.values.PSObject.Properties | Sort-Object Name | ForEach-Object {
        "{0,-28} {1,12:N1} {2}" -f $_.Name, $_.Value, $units[$_.Name]
    }
}
$ws.CloseAsync('NormalClosure', "bye", $ct).Wait()
