# Creates fake devices that carry the ids of real hardware, so Windows Update has something to offer.
Add-Type @'
using System;using System.Text;using System.Runtime.InteropServices;
public class Dev{
[StructLayout(LayoutKind.Sequential)]public struct D{public int size;public Guid c;public uint inst;public IntPtr r;}
[DllImport("setupapi.dll",SetLastError=true)]static extern IntPtr SetupDiCreateDeviceInfoList(ref Guid g,IntPtr h);
[DllImport("setupapi.dll",SetLastError=true,CharSet=CharSet.Unicode)]static extern bool SetupDiCreateDeviceInfoW(IntPtr s,string n,ref Guid g,string d,IntPtr h,int f,ref D o);
[DllImport("setupapi.dll",SetLastError=true,CharSet=CharSet.Unicode)]static extern bool SetupDiSetDeviceRegistryPropertyW(IntPtr s,ref D o,int p,byte[] b,int n);
[DllImport("setupapi.dll",SetLastError=true)]static extern bool SetupDiCallClassInstaller(int f,IntPtr s,ref D o);
public static string Add(string cls,string g,string id){var c=new Guid(g);var s=SetupDiCreateDeviceInfoList(ref c,IntPtr.Zero);var o=new D();o.size=Marshal.SizeOf(typeof(D));
if(!SetupDiCreateDeviceInfoW(s,cls,ref c,null,IntPtr.Zero,1,ref o))return "create "+Marshal.GetLastWin32Error();
var b=Encoding.Unicode.GetBytes(id+"\0\0");if(!SetupDiSetDeviceRegistryPropertyW(s,ref o,1,b,b.Length))return "id "+Marshal.GetLastWin32Error();
return SetupDiCallClassInstaller(0x19,s,ref o)?"ok":"register "+Marshal.GetLastWin32Error();}}
'@
$net='4d36e972-e325-11ce-bfc1-08002be10318'; $sys='4d36e97d-e325-11ce-bfc1-08002be10318'; $usb='36fc9e60-c465-11cf-8056-444553540000'
foreach($x in @(('Net',$net,'PCI\VEN_10EC&DEV_8125'),('Net',$net,'PCI\VEN_10EC&DEV_8168'),('Net',$net,'PCI\VEN_8086&DEV_15F3'),('System',$sys,'PCI\VEN_8086&DEV_7AE8'),('USB',$usb,'USB\VID_0BDA&PID_8153'),('Net',$net,'USB\VID_0B95&PID_1790'))){ "$($x[2]) $([Dev]::Add($x[0],$x[1],$x[2]))" }
