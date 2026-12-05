kind: fixed
release: patch

The viewer and Compare keep their sharp picture. With Compare in two places (two windows, or a second Compare), or Compare and the viewer showing different photos, each freed the large picture the other drew, then asked for it again, so the picture switched between sharp and blurred in a loop and the log filled with "Missing texture" warnings.
