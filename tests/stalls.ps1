param([string]$names, [int]$minutes, [string]$out)
$null = New-Item $out -ItemType Directory -Force
$jobs = foreach ($name in $names -split ',') {
    Start-Job -ArgumentList $name, $minutes, $out {
        param($name, $minutes, $out)
        $ErrorActionPreference = 'Continue'
        Add-Type -AssemblyName System.Drawing
        function Photo($file) {
            try {
                $ns = 'root\virtualization\v2'
                $vm = Get-WmiObject -Namespace $ns -Class Msvm_ComputerSystem -Filter "ElementName='$name'"
                $set = $vm.GetRelated('Msvm_VirtualSystemSettingData', 'Msvm_SettingsDefineState', $null, $null, 'SettingData', 'ManagedElement', $false, $null) | Select-Object -First 1
                $svc = Get-WmiObject -Namespace $ns -Class Msvm_VirtualSystemManagementService
                $img = $svc.GetVirtualSystemThumbnailImage($set.Path.Path, 800, 600).ImageData
                $bmp = New-Object Drawing.Bitmap 800, 600, ([Drawing.Imaging.PixelFormat]::Format16bppRgb565)
                $data = $bmp.LockBits((New-Object Drawing.Rectangle 0, 0, 800, 600), 'WriteOnly', 'Format16bppRgb565')
                [Runtime.InteropServices.Marshal]::Copy([byte[]]$img, 0, $data.Scan0, $img.Length)
                $bmp.UnlockBits($data); $bmp.Save($file, 'Png')
            } catch { "photo: $_" }
        }
        $end = (Get-Date).AddMinutes($minutes); $round = 0
        while ((Get-Date) -lt $end) {
            $round++
            if ((Get-VM $name).State -ne 'Off') {
                try { Stop-VM $name -Force -ErrorAction Stop } catch { Stop-VM $name -TurnOff -Force }
            }
            $clock = [Diagnostics.Stopwatch]::StartNew()
            Start-VM $name; $on = $clock.Elapsed.TotalSeconds
            $pipe = New-Object IO.Pipes.NamedPipeClientStream '.', $name, 'InOut', 'Asynchronous'
            try { $pipe.Connect(10000) } catch { "$name $round pipe: $_"; continue }
            $text = New-Object Text.StringBuilder; $buffer = New-Object byte[] 4096
            $first = $grub = $kernel = $login = $null; $looked = 0; $task = $null
            while ($clock.Elapsed.TotalSeconds -lt 600 -and -not $login) {
                if (-not $task) { $task = $pipe.ReadAsync($buffer, 0, 4096) }
                if ($task.Wait(500)) {
                    $n = $task.Result; $task = $null; if ($n -eq 0) { break }
                    $null = $text.Append([Text.Encoding]::ASCII.GetString($buffer, 0, $n)); $s = $text.ToString(); $t = [math]::Round($clock.Elapsed.TotalSeconds, 1)
                    if (-not $first) { $first = $t }
                    if (-not $grub -and $s -match 'GRUB|automatically') { $grub = $t }
                    if (-not $kernel -and $s -match '\[ +\d+\.\d+\]|Welcome to') { $kernel = $t }
                    if ($s -match 'login:') { $login = $t }
                }
                if ([math]::Floor($clock.Elapsed.TotalSeconds / 60) -gt $looked) {
                    $looked++; $vm = Get-VM $name
                    "$name $round STALL at $([int]$clock.Elapsed.TotalSeconds) s: state $($vm.State) cpu $($vm.CPUUsage) heartbeat $($vm.Heartbeat) bytes $($text.Length) first $first grub $grub kernel $kernel tail: " + ($text.ToString() -replace '[^\x20-\x7e]+', ' ' -replace '^.*(?=.{300}$)', '')
                    Photo "$out\$name-$round-$looked.png"
                }
            }
            "$name $round on $([math]::Round($on,1)) first $first grub $grub kernel $kernel login $login"
            if ($looked) { [IO.File]::WriteAllText("$out\$name-$round.txt", $text.ToString()) }
            $pipe.Dispose(); Start-Sleep 2
        }
    }
}
while ($jobs | Where-Object State -eq 'Running') { $jobs | Receive-Job; Start-Sleep 5 }
$jobs | Receive-Job
