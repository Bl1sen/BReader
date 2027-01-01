//! What the computer knows about its network.

/// Whether the connection to the internet costs by how much is used, as Windows says, or is
/// roaming or over its limit. Not known, it is taken as not.
#[cfg(windows)]
pub fn metered() -> bool {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
    let cost = || {
        let cost = NetworkInformation::GetInternetConnectionProfile()?.GetConnectionCost()?;
        let kind = cost.NetworkCostType()?;
        windows_core::Result::Ok(
            kind == NetworkCostType::Fixed
                || kind == NetworkCostType::Variable
                || cost.Roaming()?
                || cost.OverDataLimit()?,
        )
    };
    cost().unwrap_or(false)
}

#[cfg(not(windows))]
pub fn metered() -> bool {
    false
}
