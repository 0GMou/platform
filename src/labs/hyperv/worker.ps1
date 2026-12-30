# Runs the orders of the application, one JSON per line, with the tools that Windows has for Hyper-V.
# It ends when the application ends. It has no double quotes because it travels as an argument.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$WarningPreference = 'SilentlyContinue'
# The learner can have programs with commands of the same names, and Windows looks first in their folders.
$env:PSModulePath = $PSHOME + '\Modules'
# Where Hyper-V has what its orders do not reach.
$hyperv = @{ Namespace = 'root/virtualization/v2' }
# How each machine is, as its service says it. The rest are on their way to another state.
$states = @{ on = 2; off = 3; saved = 6; paused = 9 }
$powers = @{ 2 = 'on'; 3 = 'off'; 6 = 'saved'; 32779 = 'saved' }
$steady = @($powers.Keys) + $states.paused
# What its service is doing with a point of a machine: making it, going back to it or deleting it.
$pointing = 32768, 32769, 32770
# The rest have been left without their disk, or without room in it.
$healthy = 5
# What the application says. Each line is waited for from before, so what takes long knows if it has ended.
$said = New-Object IO.StreamReader ([Console]::OpenStandardInput())

# Reading fails if something that is not even of the application is deleted meanwhile. What a failed
# attempt had already found does not count.
function Read-Steadily($read) {
    for ($left = 5; ; $left--) {
        try { $answer = @(& $read); return $answer } catch { if ($left -le 0) { throw } }
        Start-Sleep -Milliseconds 200
    }
}
function Find-Machine($name) { Read-Steadily { Get-VM | Where-Object Name -ceq $name } }
# What the orders for machines say of the state and the memory of one can be from five seconds before, if another
# program has changed them. Here that is another PowerShell, which does what takes long. Its service says them as
# they are, and does with that what it is told.
function Get-System($machine) {
    Get-CimInstance @hyperv -ClassName Msvm_ComputerSystem -Filter ('Name=''' + $machine.Id + '''')
}
function Get-State($machine) { (Get-System $machine).EnabledState }
# The service goes on with the last order of an application that was killed, and refuses any other one until it
# ends.
function Wait-Machine($machine) {
    for ($left = 200; $left -gt 0; $left--) {
        $found = Get-System $machine
        $changes = @($found.OperationalStatus | Where-Object { $_ -in $pointing })
        if (-not $found -or ($found.EnabledState -in $steady -and -not $changes)) { return }
        Start-Sleep -Milliseconds 500
    }
}
# Another PowerShell can be doing the same.
function Resume-Machine($machine) {
    for ($left = 60; (Get-State $machine) -eq $states.paused; $left--) {
        try { Resume-VM -VM $machine; return } catch {
            $failure = $_
            Assert-Room $machine
            if ($left -le 0) { throw $failure }
        }
        Start-Sleep -Seconds 1
    }
}
# Where the memory of a machine goes when it is saved, and what that file was when there was nothing in it.
function Get-MemoryFile($machine) { $machine.Path + '\Virtual Machines\' + $machine.Id + '.VMRS' }
function Get-EmptyMemory($machine) { $machine.Path + '\' + $machine.Name + '.VMRS' }
# It is refused while the machine goes from one state to another.
function Stop-Machine($name) {
    for ($left = 60; ; $left--) {
        $machine = Find-Machine $name
        if ($machine -and (Get-State $machine) -eq $states.off) { return }
        try { Stop-VM -VM $machine -TurnOff -Force; return } catch { if ($left -le 0 -or -not $machine) { throw } }
        # What it had saved is read before it is thrown away, so a damaged one would keep it like that forever.
        if ($powers[[int](Get-State $machine)] -eq 'saved') {
            try { Copy-Item -LiteralPath (Get-EmptyMemory $machine) (Get-MemoryFile $machine) -Force } catch { }
        }
        Start-Sleep -Seconds 1
    }
}
function Find-Network($name) { Read-Steadily { Get-VMSwitch | Where-Object Name -ceq $name } }
function Find-Machines {
    foreach ($name in $order.names) {
        foreach ($machine in @(Find-Machine $name)) { Wait-Machine $machine; $machine }
    }
}
function Write-Answer($answer) {
    $json = ConvertTo-Json $answer -Compress -Depth 6
    # Only ASCII, so that the code page of the console does not matter.
    $json = [regex]::Replace($json, '[^\x20-\x7e]', { param($found) '\u{0:x4}' -f [int]$found.Value[0] })
    [Console]::Out.WriteLine($json)
    [Console]::Out.Flush()
}
function Get-Reason($failure) { $failure.Exception.Message.Trim() + ' [' + $failure.FullyQualifiedErrorId + ']' }

# The orders for an existing disk read its path as a pattern, although their help does not say it. One with
# brackets would be looked for among all the files of the computer, which takes minutes. The service that does
# their work takes it as it is, and so do the orders for machines and for new disks.
function Invoke-DiskService($method, $arguments) {
    $disks = Get-CimInstance @hyperv -ClassName Msvm_ImageManagementService
    $answer = Invoke-CimMethod -InputObject $disks -MethodName $method -Arguments $arguments
    if (-not $answer.Job) {
        if ($answer.ReturnValue) { throw $method + ': ' + $answer.ReturnValue }
        return $answer.SettingData
    }
    # What takes long goes on by itself, also without the application, until it is told to end. First it is new,
    # starting or running, and then it ends well, maybe with warnings, or it does not.
    $done = 0
    $is_ending = $false
    while (($job = Get-CimInstance -InputObject $answer.Job).JobState -in 2, 3, 4) {
        if ($next.IsCompleted -and -not $is_ending) {
            # While it changes by itself, it can say no.
            $asked = Invoke-CimMethod -InputObject $job -MethodName RequestStateChange -Arguments @{ RequestedState = [uint16]4 }
            $is_ending = $asked.ReturnValue -in 0, 4096
        }
        if ($job.PercentComplete -gt $done) {
            $done = $job.PercentComplete
            Write-Answer @{ done = $done }
        }
        Start-Sleep -Milliseconds 100
    }
    if ($job.JobState -notin 7, 32768) { throw $method + ': ' + $job.ErrorDescription }
}
$types = @{ Dynamic = [uint16]3; Differencing = [uint16]4 }
# How a new disk has to be, as the service reads it. It is always a VHDX.
function Get-DiskSettings($disk) {
    $disk.Format = [uint16]3
    $settings = New-CimInstance @hyperv -ClassName Msvm_VirtualHardDiskSettingData -Property $disk -ClientOnly
    $writer = [Microsoft.Management.Infrastructure.Serialization.CimSerializer]::Create()
    @{ VirtualDiskSettingData = [Text.Encoding]::Unicode.GetString($writer.Serialize($settings, 'None')) }
}
function Read-Disk($path) {
    $found = [xml](Invoke-DiskService 'GetVirtualHardDiskSettingData' @{ Path = $path })
    $disk = @{}
    foreach ($property in $found.INSTANCE.PROPERTY) { $disk[$property.NAME] = $property.VALUE }
    $disk
}
# Fails if a disk, or one of those on which it depends, cannot be read, and says why.
function Assert-Disk {
    process {
        for ($path = $_.Path; $path; $path = (Read-Disk $path).ParentPath) {
            try { [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite').Dispose() } catch {
                throw '{0} (0x{1:X8})' -f $path, $_.Exception.InnerException.HResult
            }
        }
    }
}
# Hyper-V stops a machine when what it writes does not fit, and it does not go on by itself when there is room.
function Test-Stopped($machine) {
    $system = Get-System $machine
    $system.EnabledState -eq $states.paused -and $system.HealthState -ne $healthy
}
function Assert-Room($machine) {
    if (-not (Test-Stopped $machine)) { return }
    Get-VMHardDiskDrive -VM $machine | Assert-Disk
    throw 'NoRoom: ' + $machine.Name + ': ' + (Get-System $machine).StatusDescriptions
}
# The room could have been made since then, and only going on says it.
function Resume-Stopped($machine) {
    if (-not (Test-Stopped $machine)) { return }
    try { Resume-VM -VM $machine } catch { }
    Assert-Room $machine
}
# The copy does not depend on any other disk, and nothing changes it.
function Copy-Disk($path, $target) {
    $settings = Get-DiskSettings @{ Type = $types.Dynamic; Path = $target }
    Invoke-DiskService 'ConvertVirtualHardDisk' ($settings + @{ SourcePath = $path }) | Out-Null
    Set-ItemProperty -LiteralPath $target -Name IsReadOnly -Value $true
}
# It only keeps what changes from the other one.
function New-DiskOver($under, $path) {
    $settings = Get-DiskSettings @{ Type = $types.Differencing; Path = $path; ParentPath = $under }
    Invoke-DiskService 'CreateVirtualHardDisk' $settings | Out-Null
}

# The switch that every Windows with Hyper-V has, with the same identifier. It gives internet without
# a NAT network, of which Windows only admits one, and which can belong to another program.
$internet = 'c08cb7b8-9b3c-408e-8e30-5e16a3aeb444'
$card = 'internet'
function Find-Internet { Read-Steadily { Get-VMSwitch | Where-Object Id -eq $internet } }
function Find-Card($machine) { Read-Steadily { Get-VM -Id $machine.Id | Get-VMNetworkAdapter | Where-Object Name -ceq $card } }
function Find-Point($name) { Read-Steadily { Get-VM | Where-Object Name -ceq $name | Get-VMCheckpoint | Where-Object Name -ceq $order.point } }
function Get-Free($path) { (New-Object IO.DriveInfo ([IO.Path]::GetPathRoot($path))).AvailableFreeSpace }
# What stops going back has to be known while there is still nothing lost. Another program can have a disk that the
# machines need. And what each one had in its memory is copied: if it does not fit, Hyper-V leaves the machine
# without a place for its memory, and it never works again.
$spare = 64MB
function Find-Points {
    $machines = @(Find-Machines)
    $points = @(foreach ($machine in $machines) { Find-Point $machine.Name })
    if ($points.Count -lt $machines.Count) { throw 'The point does not exist.' }
    if (-not $points) { return }
    $points | Get-VMHardDiskDrive | Assert-Disk
    $copied = foreach ($point in $points) { Get-ChildItem -LiteralPath ($point.Path + '\Snapshots') -Filter ([string]$point.Id + '.*') }
    # What they have now is deleted before.
    $deleted = foreach ($machine in $machines) { Get-Item -LiteralPath (Get-MemoryFile $machine) -ErrorAction Ignore }
    $needed = ($copied | Measure-Object Length -Sum).Sum - ($deleted | Measure-Object Length -Sum).Sum + $spare
    $free = Get-Free $points[0].Path
    if ($free -lt $needed) { throw 'NoRoom: ' + $needed + ' > ' + $free }
    $points
}

# All the machines of the computer share that switch. With these rules, one only hears the switch
# itself, so it does not see any other machine, and it cannot reach this computer nor its network.
# The address of the switch can change when the computer starts, so they are looked at each time.
function Update-Rules($found) {
    $own = (Read-Steadily { Get-VMNetworkAdapter -ManagementOS | Where-Object SwitchId -eq $internet }).MacAddress
    $cards = [Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces()
    $here = @($cards | Where-Object { $_.GetPhysicalAddress().ToString() -eq $own } |
        ForEach-Object { $_.GetIPProperties().UnicastAddresses.Address } |
        Where-Object AddressFamily -eq 'InterNetwork' | ForEach-Object ToString)
    if (-not $here) { throw 'The switch with internet has no address yet.' }

    $wanted = @('10.0.0.0/8', '100.64.0.0/10', '169.254.0.0/16', '172.16.0.0/12', '192.168.0.0/16', '224.0.0.0/3', 'fc00::/7', 'fe80::/10', 'ff00::/8' |
        ForEach-Object { @{ Action = 'Deny'; RemoteIPAddress = $_ } })
    # The names and the address of the machine do come from this computer. It asks everyone for the second.
    $wanted += @(foreach ($service in @('UDP', 53), @('TCP', 53), @('UDP', 67)) {
        foreach ($place in $here) { @{ Action = 'Allow'; RemoteIPAddress = $place; Protocol = $service[0]; RemotePort = $service[1] } }
    })
    $wanted += @{ Action = 'Allow'; RemoteIPAddress = '255.255.255.255'; Protocol = 'UDP'; RemotePort = 67 }
    $known = @(Read-Steadily { Get-VMNetworkAdapterExtendedAcl -VMNetworkAdapter $found } | Sort-Object Weight)
    $describe = { '{0} {1}' -f $_.Action, $_.RemoteIPAddress }
    if ((($known | ForEach-Object $describe) -join ',') -ne (($wanted | ForEach-Object $describe) -join ',')) {
        $known | Remove-VMNetworkAdapterExtendedAcl
        $weight = 0
        foreach ($rule in $wanted) {
            $weight++
            Add-VMNetworkAdapterExtendedAcl -VMNetworkAdapter $found -Direction Outbound -Weight $weight @rule
        }
    }

    $own = $own -replace '(..)(?=.)', '$1-'
    $known = @(Read-Steadily { Get-VMNetworkAdapterAcl -VMNetworkAdapter $found })
    if (-not ($known | Where-Object Action -eq 'Deny')) {
        Add-VMNetworkAdapterAcl -VMNetworkAdapter $found -RemoteMacAddress Any -Direction Inbound -Action Deny
    }
    $allowed = @($known | Where-Object Action -eq 'Allow')
    if ($allowed.Count -eq 1 -and $allowed[0].RemoteAddress -eq $own) { return }
    $allowed | Remove-VMNetworkAdapterAcl
    Add-VMNetworkAdapterAcl -VMNetworkAdapter $found -RemoteMacAddress $own -Direction Inbound -Action Allow
}

# A machine without cards nor discs.
function New-Machine($disk) {
    # The first generation starts with BIOS, and the second one with UEFI.
    $generation = if ($order.bios) { 1 } else { 2 }
    $machine = New-VM -Name $order.name -Generation $generation -MemoryStartupBytes ($order.memory_mib * 1MB) -VHDPath $disk -Path $order.folder
    $machine | Get-VMNetworkAdapter | Remove-VMNetworkAdapter
    $machine | Get-VMDvdDrive | Remove-VMDvdDrive
    $options = @{
        ProcessorCount = $order.processors; StaticMemory = $true; AutomaticCheckpointsEnabled = $false
        CheckpointType = 'Standard'; AutomaticStartAction = 'Nothing'; AutomaticStopAction = 'Save'
    }
    Set-VM -VM $machine @options
    if ($order.unsigned) { Set-VMFirmware -VM $machine -EnableSecureBoot Off }
    elseif (-not $order.bios) {
        # Each system has its own signature.
        $signer = if ($order.windows) { 'MicrosoftWindows' } else { 'MicrosoftUEFICertificateAuthority' }
        Set-VMFirmware -VM $machine -SecureBootTemplate $signer
    }
    Copy-Item -LiteralPath (Get-MemoryFile $machine) (Get-EmptyMemory $machine)
    # Its serial port. Only the administrators of Hyper-V can open the other end.
    Set-VMComPort -VM $machine -Number 1 -Path ('\\.\pipe\' + $order.name)
    $machine
}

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
        @{
            memory_mib = [long][Math]::Floor($system.FreePhysicalMemory / 1024)
            processors = [Environment]::ProcessorCount
            disk_mib = [long][Math]::Floor((Get-Free $order.folder) / 1MB)
        }
    }
    import = {
        # A disk that depends on another one could read any file of the learner.
        if ([uint16](Read-Disk $order.disk).Type -eq $types.Differencing) { throw 'The disk depends on another one.' }
        Copy-Disk $order.disk $order.target
    }
    'check-internet' = { if (-not (Find-Internet)) { throw 'There is no switch with internet.' } }
    'create-network' = { New-VMSwitch -Name $order.name -SwitchType Private | Out-Null }
    'create-machine' = {
        $disk = Join-Path $order.folder ($order.name + '.vhdx')
        $bytes = $order.disk_gib * 1GB
        if ($order.base) {
            New-DiskOver $order.base $disk
            if ($bytes -gt [uint64](Read-Disk $disk).MaxInternalSize) {
                Invoke-DiskService 'ResizeVirtualHardDisk' @{ Path = $disk; MaxInternalSize = [uint64]$bytes } | Out-Null
            }
        } else { New-VHD -Path $disk -SizeBytes $bytes -Dynamic | Out-Null }
        $machine = New-Machine $disk
        if ($order.nested) { Set-VMProcessor -VM $machine -ExposeVirtualizationExtensions $true }
        $number = 0
        foreach ($size in $order.extra_disks_gib) {
            $under = @($order.extra_bases)[$number]
            $number++
            $extra = Join-Path $order.folder ($order.name + '-extra' + $number + '.vhdx')
            if ($under) { New-DiskOver $under $extra }
            else { New-VHD -Path $extra -SizeBytes ($size * 1GB) -Dynamic | Out-Null }
            Add-VMHardDiskDrive -VM $machine -Path $extra -ControllerType SCSI
        }
        foreach ($link in $order.cards) { Add-VMNetworkAdapter -VM $machine -SwitchName $link[0] -StaticMacAddress $link[1] }
        if ($order.internet) {
            $found = Add-VMNetworkAdapter -VM $machine -Name $card -StaticMacAddress $order.internet -Passthru
            Update-Rules $found
            Connect-VMNetworkAdapter -VMNetworkAdapter $found -SwitchName (Find-Internet).Name
        }
        if ($order.seed) { Add-VMDvdDrive -VM $machine -Path $order.seed }
        if ($order.by_network) {
            # Its networks go after the disk. Until it has a system, only its firmware can say something in
            # its serial port, which is all that the learner sees.
            $devices = @(Get-VMHardDiskDrive -VM $machine | Where-Object Path -eq $disk) + @(Get-VMNetworkAdapter -VM $machine)
            Set-VMFirmware -VM $machine -BootOrder $devices -ConsoleMode COM1
        }
        $machine.Id.ToString()
    }
    'create-installer' = {
        $disk = Join-Path $order.folder ($order.name + '.vhdx')
        New-VHD -Path $disk -SizeBytes ($order.disk_gib * 1GB) -Dynamic | Out-Null
        $machine = New-Machine $disk
        # It starts from the disc because its disk has nothing yet.
        $drive = Add-VMDvdDrive -VM $machine -Path $order.disc -Passthru
        Set-VMFirmware -VM $machine -FirstBootDevice $drive
        Add-VMDvdDrive -VM $machine -Path $order.seed
        $disk
    }
    press = {
        $id = (Find-Machine $order.name).Id
        $keyboard = Get-CimInstance @hyperv -ClassName Msvm_Keyboard -Filter ('SystemName=''' + $id + '''')
        Invoke-CimMethod -InputObject $keyboard -MethodName TypeKey -Arguments @{ keyCode = [uint32]$order.code } | Out-Null
    }
    keep = {
        # They are in the order in which they were added, and the one of its system goes first, which with BIOS
        # is the only one in an IDE controller.
        $disks = @(Find-Machine $order.name | Get-VMHardDiskDrive |
            Sort-Object { [string]$_.ControllerType }, ControllerNumber, ControllerLocation)
        $number = 0
        $kept = foreach ($disk in $disks) {
            $copy = $order.target + '-' + $number + '.vhdx'
            $number++
            Copy-Disk $disk.Path $copy
            $copy
        }
        , @($kept)
    }
    list = { Read-Steadily {
        $systems = @(Get-CimInstance @hyperv -ClassName Msvm_ComputerSystem |
            Where-Object { $_.ElementName.StartsWith($order.prefix, 'Ordinal') -and ($_.Name -as [guid]) })
        # The first part of what identifies the settings of a machine, and each of its points, is its own.
        $memory = @{}
        $points = @{}
        if ($systems) {
            foreach ($found in Get-CimInstance @hyperv -ClassName Msvm_MemorySettingData) {
                $memory[$found.InstanceID.Split('\')[0]] = $found.VirtualQuantity
            }
            foreach ($found in Get-CimInstance @hyperv -ClassName Msvm_VirtualSystemSettingData) {
                if ($found.VirtualSystemType -eq 'Microsoft:Hyper-V:Snapshot:Realized') { $points[$found.VirtualSystemIdentifier] += @($found.ElementName) }
            }
        }
        $machines = @(foreach ($system in $systems) {
            $power = if ($system.HealthState -eq $healthy) { $powers[[int]$system.EnabledState] }
            if (-not $power) { $power = 'moving' }
            @{
                name = $system.ElementName; id = $system.Name.ToLowerInvariant(); power = $power
                memory_mib = [long]$memory['Microsoft:' + $system.Name]
                points = @($points[$system.Name] | Where-Object { $_ })
            }
        })
        $networks = @(Get-CimInstance @hyperv -ClassName Msvm_VirtualEthernetSwitch | ForEach-Object ElementName |
            Where-Object { $_.StartsWith($order.prefix, 'Ordinal') })
        @{ machines = $machines; networks = $networks }
    } }
    start = {
        $machines = @(Find-Machines)
        foreach ($machine in $machines) {
            $found = if ($order.internet) { Find-Card $machine }
            if ($found) { Update-Rules $found }
            $state = Get-State $machine
            $continues = $powers[[int]$state] -eq 'saved'
            if ($state -notin $states.on, $states.paused) {
                try { Start-VM -VM $machine } catch {
                    $failure = $_
                    # Without the hypervisor nothing starts, and it can come back.
                    if (-not (Get-CimInstance Win32_ComputerSystem).HypervisorPresent) { throw $failure }
                    Get-VMHardDiskDrive -VM $machine | Assert-Disk
                    if ($continues) { throw 'LostMemory: ' + (Get-Reason $failure) }
                    throw $failure
                }
            }
            # As with a cable, it asks for its address again, which could no longer be valid.
            if ($found -and $continues) {
                Disconnect-VMNetworkAdapter -VMNetworkAdapter $found
                Connect-VMNetworkAdapter -VMNetworkAdapter $found -SwitchName (Find-Internet).Name
            }
        }
        foreach ($machine in $machines) { Resume-Machine $machine }
    }
    'check-disk' = { foreach ($machine in @(Find-Machine $order.name)) { Assert-Room $machine } }
    'cut-internet' = { foreach ($machine in @(Find-Machines)) { Find-Card $machine | Disconnect-VMNetworkAdapter } }
    save = {
        $machines = @(Find-Machines | Where-Object { (Get-State $_) -in $states.on, $states.paused })
        foreach ($machine in $machines) { Resume-Stopped $machine }
        # Frozen all at once, none notices that another one is no longer there.
        foreach ($machine in $machines) { if ((Get-State $machine) -eq $states.on) { Suspend-VM -VM $machine } }
        foreach ($machine in $machines) { Save-VM -VM $machine }
    }
    resize = { Set-VMMemory -VM (Find-Machine $order.name) -StartupBytes ($order.memory_mib * 1MB) }
    'cut-power' = { Stop-Machine $order.name }
    # Stop-VM would wait for its system, if it has one.
    'press-button' = {
        $filter = 'SystemName=''' + (Find-Machine $order.name).Id.ToString().ToUpper() + ''''
        $button = Get-CimInstance @hyperv -ClassName Msvm_ShutdownComponent -Filter $filter
        if (-not $button) { throw 'Its system does not listen.' }
        Invoke-CimMethod -InputObject $button -MethodName InitiateShutdown -Arguments @{ Force = $true; Reason = 'It is turned off.' } | Out-Null
    }
    eject = { Read-Steadily { Get-VM | Where-Object Name -ceq $order.name | Get-VMDvdDrive } | Set-VMDvdDrive -Path $null }
    'add-point' = {
        $machines = @(Find-Machines)
        $running = @($machines | Where-Object { (Get-State $_) -eq $states.on })
        foreach ($machine in $machines) { Resume-Stopped $machine }
        try {
            # One that was not running stays frozen, so that its clock is put right when it goes on.
            foreach ($machine in $machines) { if ((Get-State $machine) -eq $states.on) { Suspend-VM -VM $machine } }
            foreach ($machine in $machines) { Checkpoint-VM -VM $machine -SnapshotName $order.point }
        } finally {
            foreach ($machine in $running) { Resume-Machine $machine }
        }
    }
    'check-point' = { Find-Points | Out-Null }
    'restore-point' = {
        $points = Find-Points
        foreach ($machine in @(Find-Machines)) { Stop-Machine $machine.Name }
        $points | Restore-VMCheckpoint -Confirm:$false
    }
    'remove-point' = {
        # One that is still being made is not there yet.
        foreach ($machine in @(Find-Machine $order.name)) { Wait-Machine $machine }
        Find-Point $order.name | Remove-VMCheckpoint -Confirm:$false
    }
    'remove-machine' = {
        foreach ($machine in @(Find-Machine $order.name)) {
            if (-not $machine.Path.StartsWith($order.folder + '\', 'OrdinalIgnoreCase')) { throw 'The machine is not in the folder of the lab.' }
            # Without its disk there can be nothing to turn off. Hyper-V does not delete one that is on.
            if ((Get-State $machine) -ne $states.off) { try { Stop-VM -VM $machine -TurnOff -Force } catch { } }
            Remove-VM -VM $machine -Force
        }
    }
    'remove-network' = { Find-Network $order.name | Remove-VMSwitch -Force }
}

$next = $said.ReadLineAsync()
while ($null -ne ($line = $next.Result)) {
    $next = $said.ReadLineAsync()
    try {
        $order = ConvertFrom-Json $line
        $answer = @{ result = (& $orders[$order.do]) }
    } catch {
        $answer = @{ error = Get-Reason $_ }
    }
    Write-Answer $answer
}
