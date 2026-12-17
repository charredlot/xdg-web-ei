class Point {
	constructor(x, y) {
		this.x = x;
		this.y = y;
	}

	clone() {
		return new Point(this.x, this.y);
	}
}

class PointWithTime extends Point {
	constructor(x, y, now) {
		super(x, y);
		this.timestamp = now ?? performance.now();
	}

	clone() {
		return new PointWithTime(this.x, this.y, this.now);
	}
}

class Line {
	constructor(start, end) {
		this.start = start.clone();
		this.end = end.clone();
	}

	clone() {
		return new Line(this.start.clone(), this.end.clone());
	}
}

async function postPointerRelative(line, mouseSensitivity) {
	const data = {
		input_type: "pointer_relative",
		dx: (line.end.x - line.start.x) * mouseSensitivity,
		dy: (line.end.y - line.start.y) * mouseSensitivity,
	};

	fetch(
		"/pointer/relative",
		{
			method: "POST",
			headers: {
				"Content-Type": "application/json"
			},
			body: JSON.stringify(data),
		}
	).then((response) => {
		if (!response.ok) {
			console.error(`HTTP reponse not ok: ${response.status}`);
		}
	})
	.catch((error) => {
		console.error(`HTTP error: ${error}`);
	});
}

async function postScroll(line, mouseSensitivity) {
	const data = {
		input_type: "scroll",
		dy: (line.end.y - line.start.y) * mouseSensitivity,
	};

	fetch(
		"/scroll",
		{
			method: "POST",
			headers: {
				"Content-Type": "application/json"
			},
			body: JSON.stringify(data),
		}
	).then((response) => {
		if (!response.ok) {
			console.error(`HTTP reponse not ok: ${response.status}`);
		}
	})
	.catch((error) => {
		console.error(`HTTP error: ${error}`);
	});
}

function initCanvasLine(canvas, mouseSensitivityInput, postData, options = {}) {
  const ctx = canvas.getContext("2d");
  const fadeDuration = options.fadeDuration ?? 500;
  const strokeStyle = options.strokeStyle ?? "green";
  const lineWidth = options.lineWidth ?? 4;
  const moveLatencyMillis = options.moveLatency ?? 100;

  let dragging = false;
  let activePointerId = null;
  let lastPoint = null;
  const lineQueue = [];
  let rafId = null;
  let mouseSensitivity = mouseSensitivityInput !== undefined ?
	parseInt(mouseSensitivityInput.value, 10) : 30;

  function getCanvasCoords(e, now) {
    const rect = canvas.getBoundingClientRect();
    return new PointWithTime(
      (e.clientX - rect.left) * (canvas.width / rect.width),
      (e.clientY - rect.top) * (canvas.height / rect.height),
      now,
    );
  }

  function addLine(start, end) {
	const line = new Line(start, end);
	lineQueue.push(line)
	postData(line, mouseSensitivity);
  }

  function onPointerDown(e) {
    if (activePointerId !== null) {
		return;
	}

	dragging = true;
	lastPoint = getCanvasCoords(e);
    activePointerId = e.pointerId;
  
    canvas.setPointerCapture(e.pointerId);
	rafId = requestAnimationFrame(render);
  }

  function onPointerMove(e) {
    if (e.pointerId !== activePointerId || !dragging) {
		return;
	}

	const now = performance.now();
	const elapsed = now - lastPoint.timestamp;
	if (elapsed < moveLatencyMillis) {
		return;
	}

    const end = getCanvasCoords(e, now);
	addLine(lastPoint, end);
	lastPoint = end;
  }

  function finishDrag(e) {
    if (e.pointerId !== activePointerId || !dragging) {
		return;
	}

    const end = getCanvasCoords(e);
	addLine(lastPoint, end);

	dragging = false;
	lastPoint = null;
    activePointerId = null;

    if (canvas.hasPointerCapture(e.pointerId)) {
      canvas.releasePointerCapture(e.pointerId);
    }
  }

  function drawLine(x1, y1, x2, y2, alpha = 1) {
    ctx.save();
    ctx.globalAlpha = alpha;
    ctx.strokeStyle = strokeStyle;
    ctx.lineWidth = lineWidth;
    ctx.lineCap = "round";
    ctx.beginPath();
    ctx.moveTo(x1, y1);
    ctx.lineTo(x2, y2);
    ctx.stroke();
    ctx.restore();
  }

  function render(now) {
    ctx.clearRect(0, 0, canvas.width, canvas.height);

    for (let i = lineQueue.length - 1; i >= 0; i--) {
      const line = lineQueue[i];
      const elapsed = now - line.end.timestamp;

      if (elapsed >= fadeDuration) {
        lineQueue.splice(i, 1);
      } else {
        const alpha = 1 - (elapsed / fadeDuration);
        drawLine(line.start.x, line.start.y, line.end.x, line.end.y, alpha);
      }
    }

	if (!dragging && lineQueue.length === 0) {
		rafId = null;
		console.log("no more lines, stopping requestAnimationFrame");
	} else {
    	rafId = requestAnimationFrame(render);
	}
  }

  canvas.addEventListener("pointerdown", onPointerDown);
  canvas.addEventListener("pointermove", onPointerMove);
  canvas.addEventListener("pointerup", finishDrag);
  canvas.addEventListener("pointercancel", finishDrag);

  function updateMouseSensitivity(e) {
	mouseSensitivity = e.target.value;
  }

  if (mouseSensitivityInput !== undefined) {
	mouseSensitivityInput.addEventListener("input", updateMouseSensitivity);
  }

  // Return a cleanup function to stop the loop and remove listeners
  return function destroy() {
    cancelAnimationFrame(rafId);
    canvas.removeEventListener("pointerdown", onPointerDown);
    canvas.removeEventListener("pointermove", onPointerMove);
    canvas.removeEventListener("pointerup", finishDrag);
    canvas.removeEventListener("pointercancel", finishDrag);
    if (mouseSensitivityInput !== undefined) {
		mouseSensitivityInput.removeEventListener("input", updateMouseSensitivity);
	}
  };
}

export function initDragPointer(canvas, mouseSensitivityInput, options = {}) {
	initCanvasLine(canvas, mouseSensitivityInput, postPointerRelative, options);
}

export function initDragScroll(canvas, mouseSensitivityInput, options = {}) {
	initCanvasLine(canvas, mouseSensitivityInput, postScroll, options);
}

export function initMouseClick(leftMouseInput) {
	function leftMouseClick(e) {
		const data = {
			input_type: "pointer_click",
			button: "left",
		};
	    fetch(
			"/pointer/click",
			{
				method: "POST",
				headers: {
					"Content-Type": "application/json"
				},
				body: JSON.stringify(data),
			}
		).then((response) => {
			if (!response.ok) {
				console.error(`HTTP reponse not ok: ${response.status}`);
			}
		})
		.catch((error) => {
			console.error(`HTTP error: ${error}`);
		});
	}

	leftMouseInput.addEventListener("click", leftMouseClick);

	return function destroy() {
	  leftMouseInput.removeEventListener("click", leftMouseClick);
	};
}
