use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    TzSpecificLocalTimeToSystemTime,
};
use windows::Win32::System::Variant::VariantTimeToSystemTime;

pub const SECOND: i64 = 10_000_000;

pub fn join(t: FILETIME) -> i64 {
    ((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64
}

pub fn now() -> i64 {
    join(unsafe { GetSystemTimeAsFileTime() })
}

pub fn from_ole(date: f64) -> Option<i64> {
    if date < 36526.0 {
        return None;
    }
    let (mut local, mut utc, mut file) = (SYSTEMTIME::default(), SYSTEMTIME::default(), FILETIME::default());
    unsafe {
        if VariantTimeToSystemTime(date, &mut local) == 0 {
            return None;
        }
        TzSpecificLocalTimeToSystemTime(None, &local, &mut utc).ok()?;
        SystemTimeToFileTime(&utc, &mut file).ok()?;
    }
    Some(join(file))
}

pub fn local(time: i64) -> SYSTEMTIME {
    let file = FILETIME { dwLowDateTime: time as u32, dwHighDateTime: (time >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        let _ = FileTimeToSystemTime(&file, &mut utc);
        let _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut local);
    }
    local
}

pub fn time_of_day(time: i64) -> String {
    let t = local(time);
    format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
}

pub fn when(time: i64) -> String {
    let (t, today) = (local(time), local(now()));
    let clock = format!("at {:02}:{:02}", t.wHour, t.wMinute);
    if (t.wDay, t.wMonth, t.wYear) == (today.wDay, today.wMonth, today.wYear) {
        clock
    } else {
        const MONTHS: [&str; 12] =
            ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        format!("on {} {} {clock}", t.wDay, MONTHS[(t.wMonth as usize + 11) % 12])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(from_ole(0.0), None);
        let noon = local(from_ole(46000.5).unwrap());
        assert_eq!((noon.wYear, noon.wMonth, noon.wDay, noon.wHour), (2025, 12, 9, 12));
        assert!(when(now()).starts_with("at "));
        assert!(when(now() + 48 * 3600 * SECOND).starts_with("on "));
    }
}
