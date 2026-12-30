package tinydroid;

import android.app.PendingIntent;
import android.content.*;
import android.content.pm.ParceledListSlice;
import android.media.*;
import android.media.session.*;
import android.net.Uri;
import android.os.*;
import android.view.KeyEvent;
import java.util.ArrayList;

/** What plays, as the app tells it: a session keeps what it hears and passes on what its controllers want. */
public final class Stage {
    /** Those that there are; the one that became active last comes first. */
    private static final ArrayList<One> all = new ArrayList<>();
    private interface Say { void to(ISessionControllerCallback c) throws RemoteException; }

    public abstract static class Manager extends ISessionManager.Stub {
        public ISession createSession(String pkg, ISessionCallback cb, String tag, Bundle info, int user) {
            One s = Sys.implement(One.class);
            s.pkg = pkg; s.cb = cb; s.tag = tag; s.info = info; s.desk = Sys.implement(Desk.class); s.desk.s = s;
            synchronized (all) { all.add(s); }
            return s;
        }
        private static One of(MediaSession.Token t) { synchronized (all) { for (One s : all) if (t != null && t.getBinder().asBinder() == s.desk) return s; } return null; }
        public void dispatchVolumeKeyEvent(String pkg, String op, boolean system, KeyEvent e, int stream, boolean music) { One s = first(); if (s != null && s.far) far(s, e); else Loud.get().key(e, stream); }
        public void dispatchVolumeKeyEventToSessionAsSystemService(String pkg, String op, MediaSession.Token t, KeyEvent e) { One s = of(t); if (s != null && s.far) far(s, e); else Loud.get().key(e, AudioManager.USE_DEFAULT_STREAM_TYPE); }
        private static void far(One s, KeyEvent e) { if (e.getAction() == KeyEvent.ACTION_DOWN) s.desk.adjustVolume(s.pkg, s.pkg, e.getKeyCode() == KeyEvent.KEYCODE_VOLUME_UP ? 1 : -1, 0); }
        public void dispatchAdjustVolume(String pkg, String op, int stream, int way, int flags) { Loud.get().adjustStreamVolume(stream, way, flags, pkg); }
        public void dispatchMediaKeyEvent(String pkg, boolean system, KeyEvent e, boolean wake) { One s = first(); if (s != null) s.desk.sendMediaButton(pkg, e); }
        public boolean dispatchMediaKeyEventToSessionAsSystemService(String pkg, MediaSession.Token t, KeyEvent e) { One s = of(t); return s != null && s.desk.sendMediaButton(pkg, e); }
        public boolean isTrusted(String pkg, int pid, int uid) { return uid == Pm.UID || uid == android.os.Process.SYSTEM_UID; }
    }
    private static One first() { synchronized (all) { for (One s : all) if (s.active) return s; } return null; }

    public abstract static class One extends ISession.Stub {
        String pkg, tag; ISessionCallback cb; Desk desk; boolean active, gone;
        Bundle info, extras; MediaMetadata meta; long length = -1; PlaybackState state; ParceledListSlice queue; CharSequence title; int rating, flags; PendingIntent launch, button;
        AudioAttributes how = new AudioAttributes.Builder().setLegacyStreamType(AudioManager.STREAM_MUSIC).build();
        /** It plays on another device, whose volume it sets by itself. */
        boolean far; int kind, most, step; String id;
        final ArrayList<ISessionControllerCallback> ears = new ArrayList<>();
        void tell(Say w) { ArrayList<ISessionControllerCallback> l; synchronized (ears) { l = new ArrayList<>(ears); } for (ISessionControllerCallback c : l) try { w.to(c); } catch (RemoteException e) { } }

        public ISessionController getController() { return desk; }
        public void destroySession() { if (gone) return; gone = true; active = false; synchronized (all) { all.remove(this); } tell(c -> c.onSessionDestroyed()); synchronized (ears) { ears.clear(); } }
        public void sendEvent(String e, Bundle b) { tell(c -> c.onEvent(e, b)); }
        public void setActive(boolean on) { active = on; if (on) synchronized (all) { if (all.remove(this)) all.add(0, this); } }
        public void setExtras(Bundle b) { extras = b; tell(c -> c.onExtrasChanged(b)); }
        public void setFlags(int f) { flags = f; }
        public void setLaunchPendingIntent(PendingIntent p) { launch = p; }
        public void setMediaButtonReceiver(PendingIntent p) { button = p; }
        public void setMetadata(MediaMetadata m, long d, String what) { meta = m; length = d; tell(c -> c.onMetadataChanged(m)); }
        public void setPlaybackState(PlaybackState s) { state = s; tell(c -> c.onPlaybackStateChanged(s)); }
        public void setQueue(ParceledListSlice q) { queue = q; tell(c -> c.onQueueChanged(q)); }
        public void setQueueTitle(CharSequence t) { title = t; tell(c -> c.onQueueTitleChanged(t)); }
        public void setRatingType(int t) { rating = t; }
        public void setCurrentVolume(int v) { step = v; tell(c -> c.onVolumeInfoChanged(desk.getVolumeAttributes())); }
        public void setPlaybackToLocal(AudioAttributes a) { far = false; how = a; tell(c -> c.onVolumeInfoChanged(desk.getVolumeAttributes())); }
        public void setPlaybackToRemote(int k, int m, String i) { far = true; kind = k; most = m; id = i; tell(c -> c.onVolumeInfoChanged(desk.getVolumeAttributes())); }
        /** Where it is by now: the app has said where it was, when, and how fast it goes. */
        PlaybackState state() {
            PlaybackState s = state;
            if (s == null || s.getState() != PlaybackState.STATE_PLAYING && s.getState() != PlaybackState.STATE_FAST_FORWARDING && s.getState() != PlaybackState.STATE_REWINDING || s.getLastPositionUpdateTime() <= 0) return s;
            long t = SystemClock.elapsedRealtime(), at = (long) (s.getPlaybackSpeed() * (t - s.getLastPositionUpdateTime())) + s.getPosition();
            return new PlaybackState.Builder(s).setState(s.getState(), Math.max(0, length >= 0 ? Math.min(at, length) : at), s.getPlaybackSpeed(), t).build();
        }
    }

    public abstract static class Desk extends ISessionController.Stub {
        One s;
        private static final int ME = android.os.Process.myPid();
        private interface Do { void to(ISessionCallback c) throws RemoteException; }
        private void ask(Do d) { if (!s.gone) try { d.to(s.cb); } catch (RemoteException e) { } }
        public void registerCallback(String p, ISessionControllerCallback c) { if (s.gone) { try { c.onSessionDestroyed(); } catch (RemoteException e) { } return; } synchronized (s.ears) { for (ISessionControllerCallback x : s.ears) if (x.asBinder() == c.asBinder()) return; s.ears.add(c); } }
        public void unregisterCallback(ISessionControllerCallback c) { synchronized (s.ears) { for (int i = s.ears.size() - 1; i >= 0; i--) if (s.ears.get(i).asBinder() == c.asBinder()) s.ears.remove(i); } }
        public String getPackageName() { return s.pkg; }
        public String getTag() { return s.tag; }
        public Bundle getSessionInfo() { return s.info; }
        public Bundle getExtras() { return s.extras; }
        public long getFlags() { return s.flags; }
        public PendingIntent getLaunchPendingIntent() { return s.launch; }
        public MediaMetadata getMetadata() { return s.meta; }
        public PlaybackState getPlaybackState() { return s.state(); }
        public ParceledListSlice getQueue() { return s.queue; }
        public CharSequence getQueueTitle() { return s.title; }
        public int getRatingType() { return s.rating; }
        public MediaController.PlaybackInfo getVolumeAttributes() {
            if (s.far) return new MediaController.PlaybackInfo(MediaController.PlaybackInfo.PLAYBACK_TYPE_REMOTE, s.kind, s.most, s.step, s.how, s.id);
            int k = AudioAttributes.toLegacyStreamType(s.how); Loud l = Loud.get();
            return new MediaController.PlaybackInfo(MediaController.PlaybackInfo.PLAYBACK_TYPE_LOCAL, VolumeProvider.VOLUME_CONTROL_ABSOLUTE, l.getStreamMaxVolume(k), l.getStreamVolume(k), s.how, null);
        }
        public void adjustVolume(String p, String op, int way, int f) { if (s.far) ask(c -> c.onAdjustVolume(p, ME, Pm.UID, way)); else Loud.get().adjustStreamVolume(AudioAttributes.toLegacyStreamType(s.how), way, f, p); }
        public void setVolumeTo(String p, String op, int v, int f) { if (s.far) ask(c -> c.onSetVolumeTo(p, ME, Pm.UID, v)); else Loud.get().setStreamVolume(AudioAttributes.toLegacyStreamType(s.how), v, f, p); }
        public boolean sendMediaButton(String p, KeyEvent e) { if (s.gone) return false; ask(c -> c.onMediaButton(p, ME, Pm.UID, new Intent(Intent.ACTION_MEDIA_BUTTON).putExtra(Intent.EXTRA_KEY_EVENT, e), 0, null)); return true; }
        public void sendCommand(String p, String what, Bundle b, ResultReceiver r) { ask(c -> c.onCommand(p, ME, Pm.UID, what, b, r)); }
        public void sendCustomAction(String p, String a, Bundle b) { ask(c -> c.onCustomAction(p, ME, Pm.UID, a, b)); }
        public void prepare(String p) { ask(c -> c.onPrepare(p, ME, Pm.UID)); }
        public void prepareFromMediaId(String p, String id, Bundle b) { ask(c -> c.onPrepareFromMediaId(p, ME, Pm.UID, id, b)); }
        public void prepareFromSearch(String p, String q, Bundle b) { ask(c -> c.onPrepareFromSearch(p, ME, Pm.UID, q, b)); }
        public void prepareFromUri(String p, Uri u, Bundle b) { ask(c -> c.onPrepareFromUri(p, ME, Pm.UID, u, b)); }
        public void play(String p) { ask(c -> c.onPlay(p, ME, Pm.UID)); }
        public void playFromMediaId(String p, String id, Bundle b) { ask(c -> c.onPlayFromMediaId(p, ME, Pm.UID, id, b)); }
        public void playFromSearch(String p, String q, Bundle b) { ask(c -> c.onPlayFromSearch(p, ME, Pm.UID, q, b)); }
        public void playFromUri(String p, Uri u, Bundle b) { ask(c -> c.onPlayFromUri(p, ME, Pm.UID, u, b)); }
        public void skipToQueueItem(String p, long id) { ask(c -> c.onSkipToTrack(p, ME, Pm.UID, id)); }
        public void pause(String p) { ask(c -> c.onPause(p, ME, Pm.UID)); }
        public void stop(String p) { ask(c -> c.onStop(p, ME, Pm.UID)); }
        public void next(String p) { ask(c -> c.onNext(p, ME, Pm.UID)); }
        public void previous(String p) { ask(c -> c.onPrevious(p, ME, Pm.UID)); }
        public void fastForward(String p) { ask(c -> c.onFastForward(p, ME, Pm.UID)); }
        public void rewind(String p) { ask(c -> c.onRewind(p, ME, Pm.UID)); }
        public void seekTo(String p, long at) { ask(c -> c.onSeekTo(p, ME, Pm.UID, at)); }
        public void rate(String p, Rating r) { ask(c -> c.onRate(p, ME, Pm.UID, r)); }
        public void setPlaybackSpeed(String p, float v) { ask(c -> c.onSetPlaybackSpeed(p, ME, Pm.UID, v)); }
    }
}
