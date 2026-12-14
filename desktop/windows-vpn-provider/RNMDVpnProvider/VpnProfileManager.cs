using System;
using System.Threading.Tasks;
using Windows.ApplicationModel;
using Windows.Networking;
using Windows.Networking.Vpn;

namespace RNMDVpnProvider
{
    internal static class VpnProfileManager
    {
        private const string ProfileName = "RNMD VPN (Experimental)";
        private static readonly VpnManagementAgent Agent = new VpnManagementAgent();

        private static async Task<VpnPlugInProfile> FindProfileAsync()
        {
            var packageFamilyName = Package.Current.Id.FamilyName;
            var profiles = await Agent.GetProfilesAsync();

            foreach (var item in profiles)
            {
                var profile = item as VpnPlugInProfile;
                if (profile != null &&
                    profile.ProfileName == ProfileName &&
                    profile.VpnPluginPackageFamilyName == packageFamilyName)
                {
                    return profile;
                }
            }

            return null;
        }

        public static async Task<string> EnsureProfileAsync()
        {
            var existing = await FindProfileAsync();
            if (existing != null)
            {
                return "RNMD VPN profile is already installed.";
            }

            var profile = new VpnPlugInProfile
            {
                ProfileName = ProfileName,
                VpnPluginPackageFamilyName = Package.Current.Id.FamilyName,
                RequireVpnClientAppUI = true,
                CustomConfiguration =
                    "<rnmd><mode>diagnostic-only</mode><route>198.18.0.0/15</route><transport>udp-loopback</transport></rnmd>"
            };
            profile.ServerUris.Add(new Uri("http://127.0.0.1:18440"));
            // Explicit split route: the rest of the machine must stay on the physical adapter.
            profile.Routes.Add(new VpnRoute(new HostName("198.18.0.0"), 15));

            var result = await Agent.AddProfileFromObjectAsync(profile);
            if (result != VpnManagementErrorStatus.Ok)
            {
                throw new InvalidOperationException("Windows could not create the RNMD VPN profile: " + result);
            }

            return "RNMD VPN profile installed. It should now appear in Windows Settings → Network & Internet → VPN.";
        }

        public static async Task<string> ConnectAsync()
        {
            await EnsureProfileAsync();
            var profile = await FindProfileAsync();
            if (profile == null)
            {
                throw new InvalidOperationException("RNMD VPN profile was not found after installation.");
            }

            if (profile.ConnectionStatus == VpnManagementConnectionStatus.Connected)
            {
                return "RNMD VPN is already connected.";
            }

            var result = await Agent.ConnectProfileAsync(profile);
            if (result != VpnManagementErrorStatus.Ok)
            {
                throw new InvalidOperationException("Windows could not connect RNMD VPN: " + result);
            }

            return "RNMD VPN connect request accepted. Check the Windows VPN status.";
        }

        public static async Task<string> DisconnectAsync()
        {
            var profile = await FindProfileAsync();
            if (profile == null)
            {
                return "RNMD VPN profile is not installed.";
            }

            if (profile.ConnectionStatus == VpnManagementConnectionStatus.Disconnected)
            {
                return "RNMD VPN is already disconnected.";
            }

            var result = await Agent.DisconnectProfileAsync(profile);
            if (result != VpnManagementErrorStatus.Ok)
            {
                throw new InvalidOperationException("Windows could not disconnect RNMD VPN: " + result);
            }

            return "RNMD VPN disconnect request accepted.";
        }
    }
}
