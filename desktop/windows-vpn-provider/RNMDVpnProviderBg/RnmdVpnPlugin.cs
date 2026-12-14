using System.Collections.Generic;
using Windows.Networking;
using Windows.Networking.Sockets;
using Windows.Networking.Vpn;
using System.Runtime.InteropServices.WindowsRuntime;

namespace RNMDVpnProviderBg
{
    // Stage 1 smoke test only. The test route is isolated from ordinary Internet traffic.
    public sealed class RnmdVpnPlugin : IVpnPlugIn
    {
        private DatagramSocket _transport;

        public void Connect(VpnChannel channel)
        {
            var transport = new DatagramSocket();
            channel.AssociateTransport(transport, null);

            // Development-only local transport. The companion package needs a loopback
            // exemption on the test PC; see Enable-LoopbackExemption.ps1.
            transport.ConnectAsync(new HostName("127.0.0.1"), "18440")
                .AsTask().GetAwaiter().GetResult();

            var clientAddresses = new List<HostName>
            {
                new HostName("10.253.0.2")
            };

            var routes = new VpnRouteAssignment
            {
                Ipv4InclusionRoutes = new List<VpnRoute>
                {
                    new VpnRoute(new HostName("198.18.0.0"), 15)
                }
            };

            channel.Start(
                clientAddresses,
                null,
                null,
                routes,
                new VpnNamespaceAssignment(),
                1500,
                1500,
                true,
                transport,
                null);

            _transport = transport;
        }

        public void Encapsulate(
            VpnChannel channel,
            VpnPacketBufferList packets,
            VpnPacketBufferList encapsulatedPackets)
        {
            // Pass the raw L3 test packets to the associated loopback UDP transport.
            // TGU counts and drops them; no Internet forwarding is performed.
            while (packets.Size > 0)
            {
                channel.AppendVpnSendPacketBuffer(packets.RemoveAtBegin());
            }

            channel.FlushVpnSendPacketBuffers();
        }

        public void Decapsulate(
            VpnChannel channel,
            VpnPacketBuffer encapBuffer,
            VpnPacketBufferList decapsulatedPackets,
            VpnPacketBufferList controlPacketsToSend)
        {
            // The test sink does not send responses. There is intentionally no inbound path yet.
        }

        public void Disconnect(VpnChannel channel)
        {
            try
            {
                channel.Stop();
            }
            finally
            {
                _transport?.Dispose();
                _transport = null;
            }
        }

        public void GetKeepAlivePayload(VpnChannel channel, VpnPacketBuffer keepAlivePacket)
        {
            // No keep-alive payload is needed for the local diagnostic transport.
        }
    }
}
