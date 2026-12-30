package tinydroid;

import android.os.IBinder;
import android.os.IInterface;
import android.os.Parcel;
import android.os.RemoteException;
import java.io.FileDescriptor;

/**
 * What code gets that asks for a service by reflection. The framework calls services as the
 * objects that they are, but an app expects a binder of another process: a class that implements
 * nothing but IBinder, has no local interface, and takes its calls as parcels.
 */
final class Remote implements IBinder {
    private final IBinder to;
    private Remote(IBinder to) { this.to = to; }
    /** Called by the runtime in place of ServiceManager.getService when that is called by reflection. */
    static IBinder get(String name) { IBinder b = Services.get(name); return b == null ? null : new Remote(b); }
    @Override public boolean transact(int code, Parcel data, Parcel reply, int flags) throws RemoteException { return to.transact(code, data, reply, flags); }
    @Override public String getInterfaceDescriptor() throws RemoteException { return to.getInterfaceDescriptor(); }
    @Override public IInterface queryLocalInterface(String descriptor) { return null; }
    @Override public boolean pingBinder() { return true; }
    @Override public boolean isBinderAlive() { return true; }
    @Override public void dump(FileDescriptor fd, String[] args) { }
    @Override public void dumpAsync(FileDescriptor fd, String[] args) { }
    @Override public void shellCommand(FileDescriptor in, FileDescriptor out, FileDescriptor err, String[] args, android.os.ShellCallback cb, android.os.ResultReceiver r) { }
    @Override public void linkToDeath(DeathRecipient recipient, int flags) { }
    @Override public boolean unlinkToDeath(DeathRecipient recipient, int flags) { return true; }
    // the framework may find out that two of them are the same service
    @Override public boolean equals(Object o) { return o instanceof Remote && ((Remote) o).to == to; }
    @Override public int hashCode() { return to.hashCode(); }
}
