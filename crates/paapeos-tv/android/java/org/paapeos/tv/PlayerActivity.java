package org.paapeos.tv;

import android.app.Activity;
import android.content.Intent;
import android.media.MediaPlayer;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.ViewGroup;

import java.util.ArrayList;

/**
 * The Android TV player, for the diagnosis page (and only for it, for
 * now): it opens the address it is given in a `MediaPlayer`, plays three
 * seconds, tries the second audio track and the first subtitle, and
 * answers the page with what it found, as lines of text whose first line
 * is the summary. A television's own player (`AVPlay` on Tizen) is the
 * same check on the other system.
 */
public final class PlayerActivity extends Activity {
    public static final String EXTRA_URL = "paapeos.url";
    public static final String EXTRA_DETAILS = "paapeos.details";
    public static final String EXTRA_OK = "paapeos.ok";

    private static final long PLAY_MS = 3000;

    private final Handler handler = new Handler(Looper.getMainLooper());
    private MediaPlayer player;
    private String url;
    private boolean answered;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        url = getIntent().getStringExtra(EXTRA_URL);
        SurfaceView view = new SurfaceView(this);
        view.setLayoutParams(new ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        setContentView(view);
        if (url == null || url.isEmpty()) {
            answer("no media address was given", false);
            return;
        }
        view.getHolder().addCallback(new SurfaceHolder.Callback() {
            @Override
            public void surfaceCreated(SurfaceHolder holder) {
                prepare(holder);
            }

            @Override
            public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
            }

            @Override
            public void surfaceDestroyed(SurfaceHolder holder) {
            }
        });
    }

    private void prepare(SurfaceHolder holder) {
        try {
            player = new MediaPlayer();
            player.setDisplay(holder.getSurface());
            player.setDataSource(url);
            player.setOnPreparedListener(new MediaPlayer.OnPreparedListener() {
                @Override
                public void onPrepared(MediaPlayer media) {
                    ArrayList<String> details = new ArrayList<String>();
                    details.add("prepared in this activity");
                    int audio = 0;
                    int subtitles = 0;
                    MediaPlayer.TrackInfo[] tracks = media.getTrackInfo();
                    for (int i = 0; i < tracks.length; i++) {
                        MediaPlayer.TrackInfo track = tracks[i];
                        String kind;
                        switch (track.getTrackType()) {
                            case MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_AUDIO:
                                kind = "AUDIO";
                                audio++;
                                break;
                            case MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_SUBTITLE:
                            case MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_TIMEDTEXT:
                                kind = "TEXT";
                                subtitles++;
                                break;
                            case MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_VIDEO:
                                kind = "VIDEO";
                                break;
                            default:
                                kind = "?";
                                break;
                        }
                        details.add(kind + " " + i);
                    }
                    String summary = "opened: " + audio + " audio, " + subtitles
                            + " subtitle tracks";
                    media.start();
                    int audioSeen = 0;
                    boolean subtitleTried = false;
                    for (int i = 0; i < tracks.length; i++) {
                        int type = tracks[i].getTrackType();
                        boolean secondAudio = type == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_AUDIO
                                && ++audioSeen == 2;
                        boolean firstSubtitle = !subtitleTried
                                && (type == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_SUBTITLE
                                || type == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_TIMEDTEXT);
                        if (secondAudio || firstSubtitle) {
                            subtitleTried = subtitleTried || firstSubtitle;
                            try {
                                media.selectTrack(i);
                                details.add("changing to track " + i + ": accepted");
                            } catch (RuntimeException e) {
                                details.add("changing to track " + i + ": refused");
                            }
                        }
                    }
                    final ArrayList<String> lines = details;
                    final String first = summary;
                    handler.postDelayed(new Runnable() {
                        @Override
                        public void run() {
                            ArrayList<String> all = new ArrayList<String>();
                            all.add(first);
                            all.addAll(lines);
                            try {
                                all.add("after " + (PLAY_MS / 1000)
                                        + " s of play the position is "
                                        + player.getCurrentPosition() + " ms");
                            } catch (RuntimeException ignored) {
                                all.add("the position could not be read");
                            }
                            answer(String.join("\n", all), true);
                        }
                    }, PLAY_MS);
                }
            });
            player.setOnErrorListener(new MediaPlayer.OnErrorListener() {
                @Override
                public boolean onError(MediaPlayer media, int what, int extra) {
                    answer("the player refused the address (what " + what
                            + ", extra " + extra + ")", false);
                    return true;
                }
            });
            player.prepareAsync();
        } catch (Exception e) {
            answer("the player could not be opened: " + e.getMessage(), false);
        }
    }

    private void answer(final String details, final boolean ok) {
        if (answered) {
            return;
        }
        answered = true;
        handler.post(new Runnable() {
            @Override
            public void run() {
                Intent intent = new Intent();
                intent.putExtra(EXTRA_DETAILS, details);
                intent.putExtra(EXTRA_OK, ok);
                setResult(RESULT_OK, intent);
                finish();
            }
        });
    }

    @Override
    protected void onDestroy() {
        handler.removeCallbacksAndMessages(null);
        if (player != null) {
            player.release();
            player = null;
        }
        super.onDestroy();
    }
}
