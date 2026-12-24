# Runs the orders of the application, one JSON per line, with the tools that Windows has for Hyper-V.
# It ends when the application ends. It has no double quotes because it travels as an argument.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$WarningPreference = 'SilentlyContinue'
$powers = @{ Running = 'on'; Off = 'off'; Saved = 'saved'; FastSaved = 'saved' }

# Listing fails if something that is not even of the application is deleted meanwhile.
function Read-Steadily($read) {
    for ($left = 5; ; $left--) {
        try { return & $read } catch { if ($left -le 0) { throw } }
        Start-Sleep -Milliseconds 200
    }
}
function Find-Machine($name) { Read-Steadily { Get-VM | Where-Object Name -ceq $name } }
function Find-Network($name) { Read-Steadily { Get-VMSwitch | Where-Object Name -ceq $name } }

$orders = @{
    check = {
        $user = New-Object Security.Principal.WindowsPrincipal ([Security.Principal.WindowsIdentity]::GetCurrent())
        $groups = 'S-1-5-32-578', 'S-1-5-32-544' | ForEach-Object { New-Object Security.Principal.SecurityIdentifier $_ }
        $service = Get-Service vmms -ErrorAction SilentlyContinue
        @{
            installed = [bool]($service -and (Get-Command New-VM -ErrorAction SilentlyContinue))
            running = [bool]($service -and $service.Status -eq 'Running')
            allowed = [bool]($groups | Where-Object { $user.IsInRole($_) })
        }
    }
    capacity = {
        $system = Get-CimInstance Win32_OperatingSystem -Property FreePhysicalMemory
        $drive = New-Object IO.DriveInfo ([IO.Path]::GetPathRoot($order.folder))
        @{
            memory_mib = [long][Math]::Floor($system.FreePhysicalMemory / 1024)
            processors = [Environment]::ProcessorCount
            disk_mib = [long][Math]::Floor($drive.AvailableFreeSpace / 1MB)
        }
    }
    import = {
        # A disk that depends on another one could read any file of the learner.
        if ((Get-VHD -Path $order.disk).VhdType -eq 'Differencing') { throw 'The disk depends on another one.' }
        Convert-VHD -Path $order.disk -DestinationPath $order.target -VHDType Dynamic
        Set-ItemProperty -LiteralPath $order.target -Name IsReadOnly -Value $true
    }
    'create-network' = { New-VMSwitch -Name $order.name -SwitchType Private | Out-Null }
    'create-machine' = {
        $disk = Join-Path $order.folder ($order.name + '.vhdx')
        New-VHD -Path $disk -ParentPath $order.base -Differencing | Out-Null
        if ($order.disk_gib * 1GB -gt (Get-VHD -Path $disk).Size) { Resize-VHD -Path $disk -SizeBytes ($order.disk_gib * 1GB) }
        $machine = New-VM -Name $order.name -Generation 2 -MemoryStartupBytes ($order.memory_mib * 1MB) -VHDPath $disk -Path $order.folder
        $machine | Get-VMNetworkAdapter | Remove-VMNetworkAdapter
        $options = @{
            ProcessorCount = $order.processors; StaticMemory = $true; AutomaticCheckpointsEnabled = $false
            CheckpointType = 'Standard'; AutomaticStartAction = 'Nothing'; AutomaticStopAction = 'Save'
        }
        Set-VM -VM $machine @options
        Set-VMFirmware -VM $machine -SecureBootTemplate MicrosoftUEFICertificateAuthority
        if ($order.nested) { Set-VMProcessor -VM $machine -ExposeVirtualizationExtensions $true }
        $number = 0
        foreach ($size in $order.extra_disks_gib) {
            $number++
            $extra = Join-Path $order.folder ($order.name + '-extra' + $number + '.vhdx')
            New-VHD -Path $extra -SizeBytes ($size * 1GB) -Dynamic | Out-Null
            Add-VMHardDiskDrive -VM $machine -Path $extra
        }
        foreach ($card in $order.cards) { Add-VMNetworkAdapter -VM $machine -SwitchName $card[0] -StaticMacAddress $card[1] }
        Add-VMDvdDrive -VM $machine -Path $order.seed
        $machine.Id.ToString()
    }
    list = { Read-Steadily {
        $machines = @(Get-VM | Where-Object { $_.Name.StartsWith($order.prefix, 'Ordinal') } | ForEach-Object {
            $power = $powers[$_.State.ToString()]
            if (-not $power) { $power = 'moving' }
            @{
                name = $_.Name; id = $_.Id.ToString(); power = $power
                memory_mib = [long]($_.MemoryAssigned / 1MB)
                points = @(Get-VMCheckpoint -VM $_ | ForEach-Object { $_.Name })
            }
        })
        $networks = @(Get-VMSwitch | Where-Object { $_.Name.StartsWith($order.prefix, 'Ordinal') } | ForEach-Object { $_.Name })
        @{ machines = $machines; networks = $networks }
    } }
    start = { $machine = Find-Machine $order.name; if ($machine.State -ne 'Running') { Start-VM -VM $machine } }
    save = { $machine = Find-Machine $order.name; if ($machine.State -eq 'Running') { Save-VM -VM $machine } }
    'cut-power' = { $machine = Find-Machine $order.name; if ($machine.State -ne 'Off') { Stop-VM -VM $machine -TurnOff -Force } }
    eject = { Get-VMDvdDrive -VM (Find-Machine $order.name) | Set-VMDvdDrive -Path $null }
    'add-point' = { Checkpoint-VM -VM (Find-Machine $order.name) -SnapshotName $order.point }
    'restore-point' = {
        $machine = Find-Machine $order.name
        if ($machine.State -ne 'Off') { Stop-VM -VM $machine -TurnOff -Force }
        Get-VMCheckpoint -VM $machine -Name $order.point | Restore-VMCheckpoint -Confirm:$false
    }
    'remove-point' = {
        Get-VMCheckpoint -VM (Find-Machine $order.name) | Where-Object Name -ceq $order.point | Remove-VMCheckpoint -Confirm:$false
    }
    'remove-machine' = {
        foreach ($machine in @(Find-Machine $order.name)) {
            if (-not $machine.Path.StartsWith($order.folder + '\', 'OrdinalIgnoreCase')) { throw 'The machine is not in the folder of the lab.' }
            if ($machine.State -ne 'Off') { Stop-VM -VM $machine -TurnOff -Force }
            Remove-VM -VM $machine -Force
        }
    }
    'remove-network' = { Find-Network $order.name | Remove-VMSwitch -Force }
}

while ($null -ne ($line = [Console]::In.ReadLine())) {
    try {
        $order = ConvertFrom-Json $line
        $answer = @{ result = (& $orders[$order.do]) }
    } catch {
        $answer = @{ error = $_.Exception.Message.Trim() + ' [' + $_.FullyQualifiedErrorId + ']' }
    }
    $json = ConvertTo-Json $answer -Compress -Depth 6
    # Only ASCII, so that the code page of the console does not matter.
    $json = [regex]::Replace($json, '[^\x20-\x7e]', { param($found) '\u{0:x4}' -f [int]$found.Value[0] })
    [Console]::Out.WriteLine($json)
    [Console]::Out.Flush()
}
