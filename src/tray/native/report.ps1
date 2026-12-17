$ErrorActionPreference = 'Stop'
[Console]::InputEncoding = [Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Windows.Forms
[Windows.Forms.Application]::EnableVisualStyles()
$edit = $env:ML_EDIT -eq '1'
$form = New-Object Windows.Forms.Form
$form.Text = $env:ML_TITLE
$form.StartPosition = 'CenterScreen'
$form.ClientSize = [Drawing.Size]::new(700,440)
$view = New-Object Windows.Forms.TextBox
$view.Multiline = $true
$view.ReadOnly = !$edit
$view.MaxLength = 0
$view.ScrollBars = 'Both'
$view.WordWrap = $false
$view.Dock = 'Fill'
$view.Font = [Drawing.Font]::new('Consolas',11)
$view.Text = [Console]::In.ReadToEnd().Replace("`r`n","`n").Replace("`n","`r`n")
$bar = New-Object Windows.Forms.FlowLayoutPanel
$bar.Dock = 'Bottom'
$bar.FlowDirection = 'RightToLeft'
$bar.Height = 40
$cancel = New-Object Windows.Forms.Button
$cancel.Text = if ($edit) {'Отмена'} else {'Закрыть'}
$cancel.DialogResult = 'Cancel'
$bar.Controls.Add($cancel)
$form.CancelButton = $cancel
if ($edit) {
    $save = New-Object Windows.Forms.Button
    $save.Text = 'Применить'
    $save.AutoSize = $true
    $save.DialogResult = 'OK'
    $bar.Controls.Add($save)
}
$form.Controls.Add($view)
$form.Controls.Add($bar)
if ($form.ShowDialog() -eq 'OK') { ConvertTo-Json -Compress -InputObject $view.Text }
$form.Dispose()
