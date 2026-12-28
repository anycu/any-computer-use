-- Where macOS's own question about pictures of windows has its Allow button ("x y"), or nothing. With "press" it is pressed.
on run argv
	tell application "System Events"
		repeat with p in (every process whose name is "UserNotificationCenter")
			repeat with w in windows of p
				if exists button "Allow" of w then
					set {x, y} to position of button "Allow" of w
					set {wide, high} to size of button "Allow" of w
					if argv contains "press" then click button "Allow" of w
					return ((x + wide div 2) as text) & " " & ((y + high div 2) as text)
				end if
			end repeat
		end repeat
	end tell
	return ""
end run
