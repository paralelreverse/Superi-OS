package tinydroid;

import android.net.DnsResolver;
import android.net.Network;
import android.os.ParcelFileDescriptor;
import android.system.*;
import java.io.*;
import java.net.*;
import java.nio.ByteBuffer;
import java.util.*;

/**
 * Questions to the name server in an app's own words (android.net.DnsResolver): for more than the address of a name, such as where the calendars of a domain are. On a phone a
 * process of the system carries them. Here a thread does, which ends with its question. The app waits at one end of a pipe, and through it comes an error number, or 0 and the answer.
 */
final class Names {
    static Network getDnsNetwork() throws ErrnoException { if (!Misc.online()) throw new ErrnoException("getDnsNetwork", OsConstants.ENONET); return Misc.Net.N; }

    static FileDescriptor resNetworkQuery(int net, String name, int c, int type, int flags) throws ErrnoException {
        ByteBuffer b = ByteBuffer.allocate(512).putShort((short) new Random().nextInt()).putShort((short) 0x100).putShort((short) 1).putInt(0).putShort((short) 0);
        for (String s : name.split("\\.")) {
            byte[] x = s.getBytes();
            if (x.length == 0 || x.length > 63 || b.remaining() < x.length + 6) throw new ErrnoException("resNetworkQuery", OsConstants.EMSGSIZE);
            b.put((byte) x.length).put(x);
        }
        b.put((byte) 0).putShort((short) type).putShort((short) c);
        return resNetworkSend(net, b.array(), b.position(), flags);
    }
    static FileDescriptor resNetworkSend(int net, byte[] msg, int len, int flags) throws ErrnoException {
        List<InetSocketAddress> to = new ArrayList<>(); for (InetAddress a : Radio.names()) to.add(new InetSocketAddress(a, 53));
        if (to.isEmpty() || len < 12) throw new ErrnoException("resNetworkSend", to.isEmpty() ? OsConstants.ENONET : OsConstants.EINVAL);
        byte[] q = Arrays.copyOf(msg, len); FileDescriptor[] p = Os.pipe();
        new Thread(() -> {
            try (DataOutputStream o = new DataOutputStream(new ParcelFileDescriptor.AutoCloseOutputStream(new ParcelFileDescriptor(p[1])))) {
                byte[] a = {}; int bad = 0;
                try { a = ask(to, q, (flags & DnsResolver.FLAG_NO_RETRY) != 0 ? 1 : 2); } catch (IOException e) { bad = e instanceof SocketTimeoutException ? OsConstants.ETIMEDOUT : OsConstants.ECONNREFUSED; }
                o.writeInt(bad); o.write(a);
            } catch (IOException e) { /* nobody waits for it any more */ }
        }, "names").start();
        return p[0];
    }
    /** Each server has five seconds, as on a phone. What does not fit into a datagram comes whole over a connection. */
    static byte[] ask(List<InetSocketAddress> to, byte[] q, int times) throws IOException {
        IOException bad = null;
        for (int i = 0; i < times; i++) for (InetSocketAddress a : to) try (DatagramSocket s = new DatagramSocket()) {
            s.setSoTimeout(5000); s.connect(a); s.send(new DatagramPacket(q, q.length));
            DatagramPacket p = new DatagramPacket(new byte[8192], 8192); byte[] b = p.getData();
            // only what has the number of the question is an answer to it
            do { p.setLength(b.length); s.receive(p); } while (p.getLength() < 12 || b[0] != q[0] || b[1] != q[1]);
            byte[] all = (b[2] & 2) == 0 ? null : whole(a, q);
            return all != null ? all : Arrays.copyOf(b, p.getLength());
        } catch (IOException e) { bad = e; }
        throw bad;
    }
    private static byte[] whole(InetSocketAddress a, byte[] q) {
        try (Socket s = new Socket()) {
            s.connect(a, 5000); s.setSoTimeout(5000); s.getOutputStream().write(ByteBuffer.allocate(q.length + 2).putShort((short) q.length).put(q).array());
            DataInputStream i = new DataInputStream(s.getInputStream()); byte[] b = new byte[i.readUnsignedShort()]; i.readFully(b); return b.length < 12 ? null : b;
        } catch (IOException e) { return null; }
    }
    static DnsResolver.DnsResponse resNetworkResult(FileDescriptor fd) throws ErrnoException {
        byte[] b = {}; try (InputStream i = new ParcelFileDescriptor.AutoCloseInputStream(new ParcelFileDescriptor(fd))) { b = libcore.io.Streams.readFullyNoClose(i); } catch (IOException e) { }
        int bad = b.length < 4 ? OsConstants.EIO : ByteBuffer.wrap(b).getInt();
        if (bad != 0) throw new ErrnoException("resNetworkResult", bad);
        byte[] a = Arrays.copyOfRange(b, 4, b.length); return new DnsResolver.DnsResponse(a, a[3] & 15);
    }
    static void resNetworkCancel(FileDescriptor fd) { libcore.io.IoUtils.closeQuietly(fd); }
}
