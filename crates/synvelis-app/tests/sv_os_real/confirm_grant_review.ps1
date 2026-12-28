# Report the center of the native Confirm button. The Rust driver owns input.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$owner = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]::new([long]$env:REVIEW_TEST_OWNER))
$descendants = [System.Windows.Automation.TreeScope]::Descendants
$dialogs = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::ClassNameProperty, '#32770')
$deadline = [DateTime]::UtcNow.AddSeconds(15)
do {
    foreach ($dialog in $owner.FindAll($descendants, $dialogs)) {
        if ($dialog.Current.ProcessId -ne [int]$env:REVIEW_TEST_PID) { continue }
        $controls = $dialog.FindAll($descendants, [System.Windows.Automation.Condition]::TrueCondition)
        $lines = ($controls | ForEach-Object { $_.Current.Name }) -join "`n" -split '\r?\n'
        if ($lines -cnotcontains 'Approve this MIDI note?' -or $lines -cnotcontains "Digest $env:REVIEW_TEST_DIGEST") { continue }
        $buttons = @($controls | Where-Object {
            $_.Current.ClassName -ceq 'CCPushButton' -and $_.Current.Name -ceq 'Confirm' -and
            $_.Current.IsEnabled -and !$_.Current.IsOffscreen
        })
        if ($buttons.Count -ne 1) { throw 'Expected one visible Confirm button' }
        $bounds = $buttons[0].Current.BoundingRectangle
        if ($bounds.Width -le 0 -or $bounds.Height -le 0) { throw 'Confirm button not visible' }
        [long]$dialog.Current.NativeWindowHandle
        [int]($bounds.X + $bounds.Width / 2)
        [int]($bounds.Y + $bounds.Height / 2)
        exit 0
    }
    Start-Sleep -Milliseconds 100
} while ([DateTime]::UtcNow -lt $deadline)
throw 'No native confirmation for the displayed digest in the test process'
