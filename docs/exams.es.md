<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/cover-exams-small.es.svg">
  <img src="images/guide/cover-exams.es.svg" alt="Guía: Hacer un simulacro. El reloj no corre hasta que tú lo digas." width="100%">
</picture></p>

[English](exams.md) · [Guía](README.es.md)

## Antes de empezar

La aplicación te enseña las condiciones: cuánto dura, si puedes volver atrás, si se puede pausar y qué material está permitido. Después crea las máquinas de todas las tareas.

Si la certificación tiene más tareas de las que caben, se sortean cada vez: tantas de cada tema como diga, siempre con una duración y una dificultad parecidas. También puedes repetir un intento con las mismas.

## Durante el simulacro

<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/exam-small.es.webp">
  <img src="images/guide/exam.es.webp" alt="Un simulacro en marcha, con seis partes numeradas: el tiempo restante, las tareas, Entregar, las máquinas, el material permitido y Volver al inicio del ejercicio" width="100%">
</picture></p>

1. **Tiempo restante.** Si el simulacro lo pide, también se ve en una ventana pequeña por encima de las demás. Al llegar a cero, se entrega solo.
2. **Tareas.** La que tiene el borde rojo es la que estás viendo. Puedes ir a otra, si la certificación lo permite, y cada una sigue como la dejaste.
3. **Entregar.** Termina el simulacro. Las máquinas se congelan y ya no puedes entrar.
4. **Máquinas** de la tarea en la que estás.
5. **Material permitido.** Lo que puedes consultar mientras dura.
6. **Volver al inicio del ejercicio.** Deshace solo esta tarea. Las demás no cambian, salvo que las condiciones digan que comparten las máquinas.

> **Importante.** Si no se puede pausar, el reloj sigue aunque cierres la aplicación. Solo se detiene mientras se preparan las máquinas de una tarea, y entonces no puedes ver ni la tarea ni las máquinas.

Si se puede pausar, cerrar la aplicación o apagar el equipo también lo pausa. El descanso entre dos partes también se puede pausar.

Mientras hay un simulacro abierto no se pueden hacer los tests ni los ejercicios de esa certificación, que podrían dar las respuestas.

## El resultado

Muestra solo lo que diga la certificación, que puede ser nada, como en el examen real.

## Sin internet

Depende de lo que pida el simulacro:

<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/cutoff-small.es.svg">
  <img src="images/guide/cutoff.es.svg" alt="Solo las máquinas: tu equipo sigue igual. Todo el equipo: solo si lo activas y lo confirmas. Si no, se corta solo en las máquinas." width="100%">
</picture></p>

El corte de todo el equipo afecta a tus demás programas. Lo hace un proceso aparte, que necesita el permiso de administrador y solo sabe hacer eso. El sistema lo deshace en cuanto ese proceso termina, también si la aplicación se cierra a la fuerza.

## Qué necesita

- **Máquinas completas.** No hay simulacros con contenedores ni en la nube, porque no pueden quedarse como estaban al pasar de una tarea a otra.
- **En Linux, para la ventana del tiempo:** un escritorio con X11 o con XWayland, como GNOME.
- **En Linux, para cortar internet en todo el equipo:** `nft` y `pkexec`. Si falta alguno, o si las máquinas están en un servidor, solo se corta en las máquinas.
